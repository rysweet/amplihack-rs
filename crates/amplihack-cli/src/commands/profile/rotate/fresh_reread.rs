//! The production re-reads of the freshness gate (issue #1870) and of the
//! live step (issue #2211): one read by the user's probe method with passive
//! readings off. Issue #2910: each returns the label of a read that said
//! nothing about its login (`measure::label_of`). Issue #3558: the first
//! step of the target confirmation, which reads again the plan logins whose
//! stored reset has passed ([`passed`]).

use super::super::cycle::Ctx;
use super::super::decide::last_good::LastGood;
use super::super::decide::target::Unfit;
use super::super::decide::target_confirm::Why;
use super::super::decide::target_msg::reject;
use super::super::decide::target_seen::Extra;
use super::super::decide::{Decision, Probed, Reading, Reason};
use super::super::fresh_msg;
use super::super::ledger::RotateLedger;
use super::super::log::Shown;
use super::super::measure::{self, ProbeLabel};
use super::super::observe::{Measurement, Snap};
use super::super::overflow::Tag;
use super::super::swap_back;
use super::Reread;
use crate::commands::profile::ProfileError;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::probe_limits::ProbeMode;
use crate::commands::profile::usage_source::SourceEnv;
use std::time::Duration;

#[path = "target_due.rs"]
mod due;
#[path = "fresh_join.rs"]
pub(super) mod join;
pub(in crate::commands::profile::rotate) use due::{cannot_run, due};

/// The settings of a re-read: the user's probe method `mode`
/// (`AMPLIHACK_PROFILE_USAGE_PROBE`), with passive readings off and the
/// deadline `left`. A `passive_max_age` of 0 also bypasses the login's
/// cached reading (issue #3726), so the re-read always sends its request,
/// and its answer becomes the reading later callers are served. So the
/// re-read reads the target the way the cycle's own measurement does, minus
/// the stored reading that made it stale:
///
/// | `mode` | Re-read |
/// |---|---|
/// | unset | direct, then the `claude` fallback (`/usage` text when credits are on) |
/// | `direct` | direct only |
/// | `auto`, `text` | the `claude` fallback only, as named; never a direct read |
///
/// A login marked as overflow is read by `/usage` in every mode but
/// `direct`, as in the measurement.
pub(in crate::commands::profile::rotate) fn reread_env(
    mode: ProbeMode,
    left: Duration,
) -> SourceEnv {
    let mut env = SourceEnv::from_env(mode, left);
    env.passive_max_age = 0;
    env
}

/// The settings of both production re-reads: [`reread_env`] with the probe
/// method `AMPLIHACK_PROFILE_USAGE_PROBE` names in the process environment
/// now. It is resolved without a warning (`measure::mode_quiet`), because
/// the cycle's measurement has already given one for a bad value, and no
/// mode is forced: a bad or empty value reads in the default order, as it
/// does in the measurement.
pub(in crate::commands::profile::rotate) fn configured_env(left: Duration) -> SourceEnv {
    reread_env(measure::mode_quiet(), left)
}

/// One read of `name` with [`configured_env`]: its live login in `~/.claude`
/// when `live`, else its profile directory.
fn reread_configured(
    ctx: &Ctx,
    name: &ProfileName,
    left: Duration,
    live: bool,
) -> (Probed, Option<ProbeLabel>) {
    let mut reader = measure::reader(ctx, configured_env(left), 1, (ctx.now)());
    // Issue #4026: the cycle's measurement has completed the live reading.
    reader.model_weeks = None;
    let p = reader.profile(name, live);
    ctx.probe_whys.note(name, &p); // Issue #3778: a re-read's reason, for the rotate log.
    let read = measure::reading(name.as_str(), &p);
    let label = if live {
        measure::probe_reading::gathered_label(&p, &read)
    } else {
        measure::label_of(&p)
    };
    (read, label)
}

/// The production re-read: one read of `name` by the user's probe method
/// with passive readings off ([`configured_env`]), bounded by `left`: what
/// remains of the gate's one time limit. At most one `claude` runs for it,
/// under the same deadline. It writes no rotate state and takes no rotate
/// lock; like any direct read it may refresh a near-expiry OAuth token
/// under Claude's `.oauth_refresh.lock`.
pub fn reread_as_configured(
    ctx: &Ctx,
    name: &ProfileName,
    left: Duration,
) -> (Probed, Option<ProbeLabel>) {
    reread_configured(ctx, name, left, false)
}

/// Issue #2211: the production re-read of the live login `name`. Like
/// [`reread_as_configured`], but it reads the login in `~/.claude` (under
/// `ctx.home`), as the cycle's measurement reads the live login, never the
/// profile directory's copy, which is stale or missing while the login is
/// live. A live read never refreshes the token (SR-3(d) in
/// `usage_cmd::RowReader::plan`; only the rotate prelude does, #1753) and
/// writes nothing.
pub fn reread_live_as_configured(
    ctx: &Ctx,
    name: &ProfileName,
    left: Duration,
) -> (Probed, Option<ProbeLabel>) {
    reread_configured(ctx, name, left, true)
}

/// The probe that replaces `old` after a re-read returned `p`, and its log
/// lines. Reject older fallback text before assigning a completion time or
/// merging model weeks. The figures have no timestamp of their own (#4167).
pub(super) fn fresh_probe(
    (ctx, snap): (&Ctx, &Snap),
    to: &ProfileName,
    old: &Probed,
    (mut p, label): (Probed, Option<ProbeLabel>),
    m: &Measurement,
    damped: bool,
    lines: &mut Vec<String>,
) -> Result<Probed, Why> {
    // Issue #2910: a spend limit is what the login reported, not a failed read.
    let spent = p.spend_limit && !p.unknown && !p.still_running && !p.carried;
    if !spent && (p.reading == Reading::Failed || p.unknown || p.still_running || p.carried) {
        lines.push(fresh_msg::failed(to));
        return Err(label.map_or(Why::Unfit(Unfit::NoReading), Why::Unknown));
    }
    if p.text {
        // A probe still running has no figures, even when the watch
        // already holds a reading of this account from another cycle.
        let at = (ctx.now)();
        if super::live::old_text::older(old, &p, at) || ctx.stored.older_text(snap, to, &p, at) {
            return Err(Why::OlderText);
        }
    }
    // Preserve any supplied evidence time for the next gate pass.
    p.observed_at.get_or_insert_with(ctx.now);
    p.carried = false;
    // Issue #1970: a re-read is made with passive readings off, so it is a
    // direct reading and never checked as a stale cached one.
    p.passive = false;
    super::super::observe::model_evidence::reread(ctx, to, old, &mut p, m, (ctx.now)());
    let shown = |p: &Probed| Shown::of(&p.for_models(ctx.settings.models));
    lines.push(fresh_msg::stale(to, &shown(old), &shown(&p)));
    if damped && !swap_back::room(&p.reading, &ctx.settings) {
        lines.push(fresh_msg::still_damped(to));
    }
    Ok(p)
}

/// The passed-reset and credit reads decide again with an unknown probe.
/// A failed read already has a line from `fresh_probe`; older text needs
/// the same rejection line as a plan target.
pub(super) fn failed_probe(
    ctx: &Ctx,
    to: &ProfileName,
    why: Why,
    lines: &mut Vec<String>,
) -> Probed {
    if why == Why::OlderText {
        lines.push(reject(to, &why, ctx.settings.target_week_max));
    }
    Probed::failed()
}

/// The other logins' probes, by name.
type Probes = Vec<(ProfileName, Probed)>;

/// Issue #3558: the first step of the target confirmation. It reads again,
/// once each, the plan logins whose stored reset has passed that the
/// decision waits on (`Seen::passed`), and decides again on each fresh
/// reading.
///
/// A stored reset at or before now says nothing about the login's room, so
/// the decision counts that login as unknown until it is read. Each read is
/// `ctx.reread` ([`reread_as_configured`] outside tests), within what is left
/// of the confirmation's one time limit (`budget` less `spent`). No read is
/// started once nothing is left, on a stop request, under the lock
/// ([`Reread::Never`]) or with no reader. A read that fails leaves the login
/// unknown, as a failed probe is, with the read's label; so does a fresh
/// reading that still shows a passed reset. Neither is read again in the
/// cycle. Issue #3962: a 429 on another login's read no longer stops this
/// read. A login whose own read in the cycle answered 429, or was declined
/// under its own retry deadline, is not read again and stays unknown. A good reading
/// replaces the stored one in the probes the cycle keeps, and the login
/// counts as confirmed, so the confirmation takes that reading if the login
/// becomes the target. One with a model's week at
/// `--week-at` is rejected as the confirmation rejects a target (#3347), so
/// it is not a target and is not read a second time. Issue #3885: not when
/// every such week is a model `--overflow-ignores-model-week` names: the
/// decision made again judges the login on its session and all-models week,
/// and a rejection would stop it holding a move onto credits. These reads
/// share the confirmation's time limit.
pub(super) fn passed(
    (ctx, snap): (&Ctx, &Snap),
    mut m: Measurement,
    mode: Reread,
    budget: Duration,
    spent: &mut impl FnMut() -> Duration,
    decide: &mut impl FnMut(Probed, Probes, &Extra, i64) -> Result<Measurement, ProfileError>,
) -> Result<Measurement, ProfileError> {
    let Some(read) = ctx.reread.filter(|_| mode == Reread::Allowed) else {
        return Ok(m);
    };
    let mut tried: Vec<ProfileName> = Vec::new();
    while let Some(to) = m.seen.passed.iter().find(|n| !tried.contains(*n)).cloned() {
        tried.push(to.clone());
        // A stub that built the measurement by hand kept no probes.
        let Some((live, mut probes)) = m.probed.clone() else {
            break;
        };
        let Some(i) = probes.iter().position(|(n, _)| n == &to) else {
            continue;
        };
        if ctx.stopping() {
            break;
        }
        let left = budget.saturating_sub(spent());
        if left.is_zero() {
            // The time limit is spent: unknown for this cycle, with the line
            // a target the confirmation could not read for time is given.
            m.fresh_lines.push(fresh_msg::time_limit(&to));
            continue;
        }
        if m.seen.extra.labels.get(&to).copied().is_some_and(own_429) {
            // Issue #3962: this login's own read in the cycle answered 429;
            // it is not read twice, and stays unknown.
            m.fresh_lines.push(fresh_msg::refused_own(&to));
            continue;
        }
        let mut lines = std::mem::take(&mut m.fresh_lines);
        let (p, label) = read(ctx, &to, left);
        let p = fresh_probe(
            (ctx, snap),
            &to,
            &probes[i].1,
            (p, label),
            &m,
            false,
            &mut lines,
        )
        .unwrap_or_else(|why| failed_probe(ctx, &to, why, &mut lines));
        let mut extra = m.seen.extra.clone();
        if p == Probed::failed() {
            // Unknown, as a probe that said nothing in the measurement is.
            if let Some(l) = label {
                extra.labels.insert(to.clone(), l);
            }
        } else if !named_only(ctx, &p) && model_rejects(ctx, &m, &to, &p) {
            let s = &ctx.settings;
            lines.push(reject(&to, &Why::ModelWeek(s.week_at), s.target_week_max));
            extra.rejected.insert(to.clone());
        } else {
            extra.confirmed.insert(to.clone());
        }
        probes[i].1 = p;
        m = decide(live, probes, &extra, m.measured_at)?;
        m.fresh_lines = lines;
    }
    Ok(m)
}

/// Issue #2820: when the reading the decision used for a target was taken.
/// For a failed probe that is the last good reading standing in for it
/// (`sub`), and nothing without one; nothing for a read still running or
/// unknown; a carried result's own time, which it may not have; otherwise
/// the passive reading's time, or `measured_at` for a read made in this
/// cycle.
pub(in crate::commands::profile::rotate) fn taken_at(
    p: &Probed,
    measured_at: i64,
    sub: Option<&LastGood>,
) -> Option<i64> {
    if p.reading == Reading::Failed {
        return sub.map(|lg| lg.at);
    }
    if p.still_running || p.unknown {
        return None;
    }
    if p.carried {
        return p.observed_at;
    }
    Some(p.observed_at.unwrap_or(measured_at))
}

/// A probe's per-model week reaches `--week-at`.
pub(super) fn probe_full(ctx: &Ctx, p: &Probed) -> bool {
    p.for_models(ctx.settings.models)
        .windows
        .model_week_reached(ctx.settings.week_at)
}

/// Issue #3689: whether [`probe_full`] rejects the target `to`. It does not
/// when every spent model week of the fresh reading is a model
/// `--overflow-ignores-model-week` names and the move is off overflow, or is
/// the one the overflow rule took ahead of overflow (`Seen::model_way`):
/// those moves are judged on the session and the all-models week, and the
/// decision made again on the fresh reading judges them.
pub(super) fn model_rejects(ctx: &Ctx, m: &Measurement, to: &ProfileName, p: &Probed) -> bool {
    let taken = m.seen.model_way.as_ref().is_some_and(|(n, _)| n == to);
    let judged = taken || matches!(m.tag, Some(Tag::On | Tag::Out));
    probe_full(ctx, p) && !(named_only(ctx, p) && judged)
}

/// Whether `p` has a spent model week and every one is of a model
/// `--overflow-ignores-model-week` names.
fn named_only(ctx: &Ctx, p: &Probed) -> bool {
    let s = &ctx.settings;
    let named = s.overflow_ignores_model_week;
    p.for_models(s.models)
        .windows
        .ignored_model(s.week_at, named)
        .is_some()
}

/// Issue #4103: an earlier answer used the confirmation and `to` now ranks
/// first. Note that `to` was left unread and rank the logins confirmed in
/// this cycle before the others from here on.
/// Returns whether to decide again on that order: once a cycle, and not for a
/// move that is only an improvement, which stays a stay.
pub(super) fn confirmed_first(
    (m, to): (&Measurement, &ProfileName),
    extra: &mut Extra,
    lines: &mut Vec<String>,
) -> bool {
    let line = fresh_msg::confirmation_used(to);
    if !lines.contains(&line) {
        lines.push(line);
    }
    let upgrade =
        matches!(&m.decision, Decision::Swap { reason, .. } if *reason == Reason::Upgrade);
    !upgrade && !std::mem::replace(&mut extra.confirmed_first, true)
}

/// A target without confirmation leaves the existing stay explanation visible.
pub(super) fn stay_unconfirmed(ctx: &Ctx, m: &mut super::super::observe::Measurement) {
    use super::super::decide::{target::NoMove, target_msg};
    m.decision = Decision::Stay;
    m.seen.why = Some(NoMove::Unconfirmed);
    m.note = target_msg::stay_note(&NoMove::Unconfirmed, &ctx.settings);
}

/// From the ledger: the login the last swap left and when, and the bound
/// a target reading must be newer than, the last swap or the previous
/// cycle's measurement, capped at `measured_at` (#2211, #3181).
pub(super) fn departure(
    ledger: Option<&RotateLedger>,
    measured_at: i64,
) -> (Option<(String, i64)>, Option<i64>) {
    ledger.map_or((None, None), |l| {
        let last = l
            .swapped_at
            .max(l.last_cycle.as_ref().and_then(|c| c.measured_at));
        let bound = last.map(|b| b.min(measured_at).saturating_sub(1));
        (l.previous.clone().zip(l.swapped_at), bound)
    })
}

/// Issue #3962: whether `label` says a login's own read in the cycle answered
/// HTTP 429 or was declined under its own retry deadline, so that login is
/// not read again in the cycle.
fn own_429(label: ProbeLabel) -> bool {
    super::super::damp::is_429(Some(label))
}

/// A measured live session at or above the threshold keeps the confirmation
/// after a fresh answer shows no room. A change of rank alone spends it.
pub(super) fn keeps_confirmation(
    ctx: &Ctx,
    live: &Probed,
    to: &ProfileName,
    p: &Probed,
    ceiling: u8,
    model_full: bool,
) -> bool {
    use super::super::decide::{Measured, session_room, target};

    let s = &ctx.settings;
    let Reading::Measured { session, .. } = live.aggregate_reading() else {
        return false;
    };
    if session < f64::from(s.session_at) {
        return false;
    }
    let candidate = Measured::new(to.clone(), &p.for_models(s.models));
    let room = target::live_room(&live.for_models(s.models).reading, false);
    model_full
        || !session_room::has_session_room(s, &candidate)
        || !target::fit(&candidate, ceiling)
            .is_ok_and(|r| u16::from(r) >= target::relief_floor(room, s.margin))
}
