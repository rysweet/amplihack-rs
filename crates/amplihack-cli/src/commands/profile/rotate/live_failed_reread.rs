//! What a failed live re-read leaves to the cycle's decision, for `step` in
//! `live_fresh.rs`.
//!
//! Issue #3488: a live login with a limit event this cycle is known to have
//! no room, so the decision made with that event counted stands
//! ([`live_limit_counted`]).
//!
//! Issue #3489: otherwise the cycle asks the question #3413 asks after a
//! failed probe in the hold: do the readings it already has show high use
//! ([`known_high_through`])? A held level at or above `--session-at` or
//! `--week-at`, an applicable peak, or a session projection that crosses
//! `--session-at` within the look-ahead of a good reading (issue #4151,
//! `Series::ahead` past the cycle's clock) is evidence. With evidence the
//! cycle decides as for a live login at that threshold ([`on_evidence`]),
//! and a swap ends its line with the evidence. Without it the login is kept.
//! No read is made here and no figure is stored.

use super::super::super::cycle::Ctx;
use super::super::super::damp::high_use::{Evidence, known_high_through};
use super::super::super::decide::Decision;
use super::super::super::fresh_msg;
use super::super::super::observe::{Measurement, Snap, decide_with, model_evidence};
use super::forced::Why;
use super::{Basis, Outlook};
use crate::commands::profile::ProfileError;
use crate::commands::profile::name::ProfileName;

/// Issue #3488: whether the decision `m` made for this cycle counted a limit
/// event on the live login `name` as no room (issue #3997: an event this
/// cycle read, `Extra::limited`). This is the same test as `decide_with`
/// makes: an event on a login that is not an overflow profile.
pub(super) fn live_limit_counted(snap: &Snap, name: &ProfileName, m: &Measurement) -> bool {
    !snap.decision_overflow().iter().any(|e| &e.name == name)
        && m.seen.extra.limited.contains_key(name)
}

/// Issue #3489: the decision for `m` after a failed live re-read of `name`
/// at the cycle's clock `t`, when the readings the cycle already has show
/// high use, or `None` to keep the login. `stale` is the cached session and
/// week figures the step judged stale.
///
/// The evidence is #3413's, from the readings taken since the last swap (all
/// of them when the ledger records none) up to `t`, and the projection must
/// cross before the next cycle can read again. The peaks come from the ledger's high water. A missing
/// ledger means no swap and no peaks; a ledger that cannot be read is an
/// error, as it is for the decision.
///
/// With evidence, the outlook puts the live login at the threshold the
/// evidence is for: session evidence raises the session figure to at least
/// `--session-at` (and to a higher held level), week evidence raises the week
/// figure to its level. A target's session is compared with the last held
/// reading of the open window, not with the rejected one (issue #4151,
/// `Outlook::held`). The cycle is then decided again on the probes as
/// measured, as for any outlook (`affinity::with_outlook`):
///
/// - a swap: returned, and its line ends with the evidence;
/// - the ALERT, or its stay note: returned, as for a limit event (#3488);
/// - a stay, which affinity gives when only a confirmed crossing has
///   capacity: the outlook is cleared and `None` keeps the login.
///
/// An overflow live login is never asked: its rules do not read the session
/// figure, and it is kept as before.
pub(super) fn on_evidence(
    ctx: &mut Ctx,
    snap: &Snap,
    name: &ProfileName,
    t: i64,
    stale: (f64, f64),
    m: &mut Measurement,
) -> Result<Option<Measurement>, ProfileError> {
    if snap.decision_overflow().iter().any(|e| &e.name == name) {
        return Ok(None);
    }
    let Some((probe, probes)) = m.probed.clone() else {
        return Ok(None);
    };
    let mut ledger = ctx.rs.load_ledger()?;
    // Issue #4031: a peak that a reset ended is no evidence.
    let (named, cycle) = ((name, &probe), (m.measured_at, &m.seen.extra));
    model_evidence::lift(ctx, &mut ledger, std::iter::once(named), cycle, t);
    let since = ledger.as_ref().and_then(|l| l.swapped_at);
    let high_water = ledger.map(|l| l.high_water).unwrap_or_default();
    let s = &ctx.settings;
    let since = since.unwrap_or(i64::MIN);
    // Issue #4151: a failed read does not shorten the look-ahead.
    let look = i64::try_from(ctx.live_series.ahead(s.interval)).unwrap_or(i64::MAX);
    let (series, until) = (&ctx.live_series, t.saturating_add(look));
    let Some(evidence) = known_high_through(series, &high_water, name, since, until, t, s) else {
        return Ok(None);
    };
    let at = f64::from(s.session_at);
    // Issue #4151: what the open window last showed, so no reset is crossed.
    let last = series.after_swap(name, since).next();
    let last = last.filter(|p| p.at <= t && p.open_at(t));
    let level = match &evidence {
        Evidence::Level {
            window: "session",
            used,
            ..
        } => Some(*used),
        _ => None,
    };
    let held = last.map(|p| p.session).into_iter().chain(level);
    let held = held.reduce(f64::max);
    let (session, week) = stale;
    let (session, week) = match &evidence {
        Evidence::Level {
            window: "week",
            used,
            ..
        } => (session, week.max(*used)),
        Evidence::Level { used, .. } => (session.max(at).max(*used), week),
        Evidence::Projection { .. } => (session.max(at), week),
    };
    ctx.live_outlook = Some(Outlook {
        name: name.clone(),
        session,
        week,
        basis: Basis::Substituted,
        floor: 0,
        quiet: false,
        evidence: Some(evidence),
        held,
    });
    let mut again = decide_with(ctx, snap, probe, probes, m.measured_at, &m.seen.extra)?;
    if again.decision == Decision::Stay {
        ctx.live_outlook = None;
        return Ok(None);
    }
    again.fresh_lines = std::mem::take(&mut m.fresh_lines);
    Ok(Some(again))
}

/// What a failed live re-read of `name` leaves to the cycle `m` at `t`.
/// `stale` is the cached session and week figures when the reading was
/// `Measured`, `None` when it was full (`Exhausted`). `why` is the issue
/// #3774 reason the login was read again, if any.
///
/// - Issue #3774, a reset that has passed ([`Why::Passed`]): the stale
///   figures come from a window that has ended, so they are no evidence.
///   A limit event keeps the decision (#3488); otherwise the login is
///   kept for the cycle and the next cycle reads again.
/// - A full reading read again for another reason: its figures stand as
///   evidence, as before #3774, so the decision made on them stands.
/// - Otherwise the rules of #3458, #3488 and #3489: a model week at
///   `--week-at` or a limit event keeps the decision, high-use evidence
///   decides as at the threshold ([`on_evidence`]), else the login is kept.
pub(super) fn after(
    ctx: &mut Ctx,
    snap: &Snap,
    name: &ProfileName,
    t: i64,
    stale: Option<(f64, f64)>,
    why: Option<Why>,
    mut m: Measurement,
) -> Result<Measurement, ProfileError> {
    if why == Some(Why::Passed) {
        if live_limit_counted(snap, name, &m) {
            return Ok(m);
        }
        kept(name, &mut m);
        return Ok(m);
    }
    let Some(stale) = stale else {
        return Ok(m);
    };
    let model_week = (m.probed.as_ref()).is_some_and(|(p, _)| {
        p.for_models(ctx.settings.models)
            .windows
            .model_week_reached(ctx.settings.week_at)
    });
    if model_week || live_limit_counted(snap, name, &m) {
        return Ok(m);
    }
    if let Some(again) = on_evidence(ctx, snap, name, t, stale, &mut m)? {
        return Ok(again);
    }
    kept(name, &mut m);
    Ok(m)
}

/// The live login `name` kept for the cycle `m`, with the keep-live line.
fn kept(name: &ProfileName, m: &mut Measurement) {
    m.fresh_lines.push(fresh_msg::kept_live(name));
    m.decision = Decision::Stay;
    m.note = None;
}
