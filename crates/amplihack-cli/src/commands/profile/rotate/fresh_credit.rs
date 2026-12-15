//! Issue #3728, point 12: an `overflow-in` move onto a credit login is
//! decided on a reading of that login taken in the cycle, or, after a read
//! of the cycle answered HTTP 429 (issue #3734), not made unread.
//!
//! A cycle can decide on the reading the watch kept of a credit login in
//! place of a read (`event_read::Stored::usable`, marked `carried`). A watch
//! cycle's walk of the candidates (`walk_read`) reaches the credit logins
//! last, and stops early when a read answers HTTP 429, when the cycle's
//! deadline passes or when a stop is requested. A cycle woken by an event
//! takes figures from a reading taken within `--interval` (issue #2909). The
//! live step (issue #2211) decides again after the walk, on the live login's
//! projected session, so a live credit login's projected trigger is first
//! seen after the walk has ended. Within a window a login's use only rises,
//! so a kept reading can show a credit login below `--session-at` that is
//! now above it, and the call made before the move (issue #3627) says
//! nothing about its session. An `overflow-in` target is chosen by tier, not
//! by reading, so the confirmation of a target chosen by reading
//! (`fresh::gated_target`) does not cover it.
//!
//! So, while the decision is an `overflow-in` move onto a credit login whose
//! reading is carried ([`carried`]), the freshness gate reads that login
//! once, with its own reader and within its one time limit, and decides
//! again on what the read finds ([`read_into`]): `reread: <name> reading
//! stale ...; fresh ...`. The gate does this before it confirms a target
//! chosen by reading, and again whenever a decision it makes again moves
//! onto such a login. A read that says nothing, HTTP 429 included, leaves
//! the login with no reading for the rest of the cycle (`reread: <name>
//! failed; treated as unknown`). So does a read answered with a stored
//! (passive or cached) reading, which is no read made (issue #3848). Issue
//! #3778: it stays a target, as any credit login whose read failed does,
//! and the entry call decides. So does a login that cannot be read: under
//! the lock (`Reread::Never`), with no reader, or with nothing left of the
//! time limit (`reread: <name> time limit reached; treated as unknown`). On
//! a stop request no read is made and the cycle stays. After a read of the
//! cycle answered HTTP 429, the gate's own read included, such a login is
//! entered only when the live login cannot still run (issue #3734, below).
//!
//! Issue #3734: once a usage read of the cycle was refused (HTTP 429), the
//! login is not read (`reread: <name> not read after HTTP 429`), and while
//! the live login can still run ([`live_can_run`]) no move is made onto it:
//! the cycle stays ([`after_refusal`]), and a later cycle that can read the
//! login makes the move. The same holds for any credit login the cycle did
//! not read, with a kept reading or none, its own read refused included
//! ([`hold_unread`]); a login the cycle read counts as read even when the
//! read showed no figures. A live login whose sign-in has ended, or that is
//! excluded, cannot still run. Otherwise a live credit login can still run
//! unless it is blocked: a full session or week window is not a limit on it.
//! A live plan login can still run unless it is blocked or its session or
//! all-models week is at 100%; one model's week at 100% does not stop it,
//! and nor does a read of it that failed. When the live login
//! cannot still run, the decision stands on the login's kept reading, the
//! entry call decides, and the swap line marks the target `unconfirmed` (not
//! read after HTTP 429). A kept reading at or above `--session-at`, taken
//! because no login below it can be, keeps that line's words that no login
//! below `--session-at` had room.
//!
//! Each read replaces a carried reading with one of the cycle, so the gate
//! reads each credit login at most once. The API key is never read: its
//! reading is the synthetic one, which is never carried.
//!
//! Issue #3778: a move onto a credit login chosen by reading (an
//! `overflow-out` move off the API key) is confirmed by the gate like any
//! other, except when that login's probe failed in the cycle ([`gated`]).
//! Such a login has no reading for the gate to confirm or reject, and a
//! rejection would leave it out by making it read failed, which no longer
//! leaves a credit login out: the decision made again would choose it again
//! and the cycle would stay. The gate leaves it, as it leaves an
//! `overflow-in` target, to the entry call (`credit_entry`), which decides
//! whether it is entered. For the same reason, the gate's rejection
//! (`Extra::rejected`) never leaves a credit login out on its own: a credit
//! login rejected after a read is then a failed credit target, and the entry
//! call decides on it.

use super::super::cycle::Ctx;
use super::super::decide::target_confirm::{Limit, Unconfirmed};
use super::super::decide::target_seen::Extra;
use super::super::decide::{Decision, Probed, Reading, Reason, Win};
use super::super::fresh_msg;
use super::super::measure::ProbeLabel;
use super::super::observe::{Measurement, Snap, live_name};
use super::super::overflow::Tag;
use super::Reread;
use super::reread::fresh_probe;
use crate::commands::profile::ProfileError;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::overflow::PLATFORM_TIER;
use std::collections::BTreeSet;
use std::time::Duration;

/// The other logins' probes, by name.
type Probes = Vec<(ProfileName, Probed)>;

/// Issue #3778: the credit logins of `snap`'s decision order, by the test
/// the decision and the entry call use: an entry whose tier is not the API
/// key's.
pub(in crate::commands::profile::rotate) fn logins(snap: &Snap) -> BTreeSet<ProfileName> {
    let order = snap.decision_overflow().into_iter();
    order
        .filter(|e| e.tier != PLATFORM_TIER)
        .map(|e| e.name)
        .collect()
}

/// The target the gate confirms ([`super::gated_target`]), or `None` when
/// it is a credit login (one of `credit`) whose probe failed in the cycle,
/// rejected by the gate included (issue #3778). Such a login has no reading
/// to confirm, and its entry call decides. A read still running and a
/// carried reading are confirmed as before.
pub(in crate::commands::profile::rotate) fn gated<'a>(
    m: &'a Measurement,
    credit: &BTreeSet<ProfileName>,
) -> Option<&'a ProfileName> {
    let to = super::gated_target(&m.decision)?;
    let failed = m.probed.as_ref().is_some_and(|(_, probes)| {
        probes
            .iter()
            .any(|(n, p)| n == to && p.reading == Reading::Failed && !p.carried && !p.still_running)
    });
    let rejected = m.seen.extra.rejected.contains(to);
    let left = credit.contains(to) && (failed || rejected);
    (!left).then_some(to)
}

/// The credit login that an `overflow-in` decision in `m` moves onto on a
/// carried reading, or on a passive or cached one, which is treated as
/// carried: it is read first (issue #3848).
pub(super) fn carried(m: &Measurement) -> Option<ProfileName> {
    let Decision::Swap {
        reason: Reason::OverflowIn,
        to,
    } = &m.decision
    else {
        return None;
    };
    let (_, probes) = m.probed.as_ref()?;
    probes
        .iter()
        .any(|(n, p)| n == to && (p.carried || p.passive))
        .then(|| to.clone())
}

/// What [`read_into`] did.
pub(super) enum Credit {
    /// The login was read, or could not be, and the decision is made again.
    Read,
    /// A stop was requested: no read, and the cycle stays.
    Stopped,
    /// Issue #3734: a read of the cycle was refused, so no read was made and
    /// the probe is unchanged; [`after_refusal`] decides what follows.
    Refused,
}

/// Reads the credit login `to` once and puts what the read finds in its
/// place in `probes`, with the read's label in `extra` and its line in
/// `lines`; `left` is what is left of the gate's time limit. No read on a
/// stop request or after a refused read of the cycle.
pub(super) fn read_into(
    ctx: &Ctx,
    m: &Measurement,
    to: &ProfileName,
    (probes, extra, lines): (&mut Probes, &mut Extra, &mut Vec<String>),
    (mode, left): (Reread, Duration),
) -> Credit {
    if ctx.stopping() {
        return Credit::Stopped;
    }
    let Some(i) = probes.iter().position(|(n, _)| n == to) else {
        return Credit::Read;
    };
    // Issue #3734: a usage read of the cycle was refused; none follows.
    if extra.refused() {
        lines.push(fresh_msg::refused_kept(to));
        extra.labels.insert(to.clone(), ProbeLabel::NotReadRefused);
        return Credit::Refused;
    }
    probes[i].1 = match ctx.reread.filter(|_| mode == Reread::Allowed) {
        Some(_) if left.is_zero() => {
            lines.push(fresh_msg::time_limit(to));
            Probed::failed()
        }
        Some(reader) => {
            let (p, label) = reader(ctx, to, left);
            if let Some(l) = label {
                extra.labels.insert(to.clone(), l);
            }
            // Issue #3848: a reading served from store is no read made, so
            // it is a failed read and a move onto the login never stands on
            // it. Tested on the reader's answer: `fresh_probe` clears the flag.
            let p = if p.passive { Probed::failed() } else { p };
            fresh_probe(ctx, to, &probes[i].1, p, m, false, lines)
        }
        // Under the lock, or with no reader: no read is made.
        None => Probed::failed(),
    };
    Credit::Read
}

/// Issue #3734: what the hold after HTTP 429 needs to know of the live login
/// of `snap`, besides its reading.
#[derive(Clone, Copy)]
pub(super) struct Live {
    /// An overflow login, a credit login or the API key, as the overflow
    /// rule counts it.
    pub over: bool,
    /// Its sign-in has ended (`Snap::ended_owner`) or it is on the exclude
    /// list (`Snap::live_excluded`): the cycle leaves it, so it cannot run.
    pub gone: bool,
}

/// Issue #3734: the live login of `snap`, as [`Live`] describes it.
pub(super) fn live(snap: &Snap) -> Live {
    let order = snap.decision_overflow();
    let over = live_name(&snap.live).is_some_and(|n| order.iter().any(|e| &e.name == n));
    let gone = snap.ended_owner.is_some() || snap.live_excluded;
    Live { over, gone }
}

/// Issue #3734: whether the live login of `m` can still run. A live login
/// whose sign-in has ended or that is excluded cannot. A live overflow login
/// is otherwise stopped only by a block (`Seen::live_spent`): a full session
/// or week window is not a limit on a credit login. A live plan login is
/// stopped by a block (`Seen::live_blocked`) or by its session or all-models
/// week at 100%; one model's week at 100% does not stop it, and nor does a
/// read of it that failed, which is no evidence that it cannot serve.
fn live_can_run(m: &Measurement, live: Live) -> bool {
    if live.gone {
        return false;
    }
    if live.over {
        return !m.seen.live_spent;
    }
    let full = |w: Option<Win>| w.is_some_and(|w| w.used >= 100.0);
    let spent = m.probed.as_ref().is_some_and(|(live, _)| {
        let session =
            matches!(live.reading, Reading::Exhausted { session: Some(s), .. } if s >= 100.0);
        session || full(live.windows.session) || full(live.windows.week)
    });
    !m.seen.live_spent && m.seen.live_blocked.is_none() && !spent
}

/// Issue #3734: `m` made a stay on the unconfirmed note, with the overflow
/// tag of a stay: `on` on a live overflow login, none otherwise.
fn stay(ctx: &Ctx, m: &mut Measurement, live: Live) {
    super::reread::stay_unconfirmed(ctx, m);
    m.tag = live.over.then_some(Tag::On);
    m.seen.unconfirmed = None;
}

/// Issue #3734: the decision after [`read_into`] made no read of the credit
/// login `to` because a read of the cycle was refused. While the live login
/// can still run, a stay. Otherwise the move onto `to` stands on its kept
/// reading, the entry call decides, and the swap line marks it unconfirmed.
/// `extra` is the cycle's, and `m.seen.extra` becomes a copy of it.
pub(super) fn after_refusal(
    ctx: &Ctx,
    m: &mut Measurement,
    to: &ProfileName,
    (probes, extra): (&Probes, &Extra),
    live: Live,
) {
    m.seen.extra = extra.clone();
    if live_can_run(m, live) {
        stay(ctx, m, live);
        return;
    }
    let at = probes
        .iter()
        .find(|(n, _)| n == to)
        .and_then(|(_, p)| p.observed_at);
    let age = at.map_or(0, |at| u64::try_from((ctx.now)() - at).unwrap_or(0));
    let why = Unconfirmed::NotTried {
        limit: Limit::Refused,
        age,
    };
    m.seen.unconfirmed = Some((to.clone(), why));
}

/// Issue #3734: makes `m` a stay when a read of the cycle was refused, the
/// live login can still run and the decision moves onto a credit login of
/// `credit` that the cycle did not read: one on a kept or stored reading
/// (issue #3848: a stored reading is no read made), or one whose read said
/// nothing (`unknown`), its own refused read included. A login the
/// cycle read counts as read even when the read showed no figures, as
/// `credit_fallback_hook::read_now` counts it. Otherwise leaves `m` as it is.
pub(super) fn hold_unread(
    ctx: &Ctx,
    m: &mut Measurement,
    credit: &BTreeSet<ProfileName>,
    live: Live,
) {
    let Decision::Swap { to, .. } = &m.decision else {
        return;
    };
    let unread = m.probed.as_ref().is_some_and(|(_, probes)| {
        probes
            .iter()
            .any(|(n, p)| n == to && (p.carried || p.passive || p.unknown))
    });
    if credit.contains(to) && unread && m.seen.extra.refused() && live_can_run(m, live) {
        stay(ctx, m, live);
    }
}

/// Whether the decision is made again after [`read_into`] answered `read`
/// for `to`: yes after a read. On a stop request `m` becomes a stay; after a
/// refused read, [`after_refusal`] decides.
pub(super) fn goes_on(
    ctx: &Ctx,
    m: &mut Measurement,
    (read, to): (Credit, &ProfileName),
    state: (&Probes, &Extra),
    live: Live,
) -> bool {
    match read {
        Credit::Read => return true,
        Credit::Stopped => m.decision = Decision::Stay,
        Credit::Refused => after_refusal(ctx, m, to, state, live),
    }
    false
}

/// `m` with each credit login of [`carried`] read and decided again on, by
/// [`read_into`] and `decide`, until the decision moves onto none. On a stop
/// request the decision is a stay; after a refused read, [`after_refusal`].
/// `live_now`: the live login, as [`live`] describes it.
pub(super) fn read(
    ctx: &Ctx,
    mut m: Measurement,
    (mode, live_now): (Reread, Live),
    budget: Duration,
    spent: &mut impl FnMut() -> Duration,
    decide: &mut impl FnMut(Probed, Probes, &Extra, i64) -> Result<Measurement, ProfileError>,
) -> Result<Measurement, ProfileError> {
    while let Some(to) = carried(&m) {
        let Some((live, mut probes)) = m.probed.clone() else {
            break;
        };
        let mut lines = std::mem::take(&mut m.fresh_lines);
        let mut extra = m.seen.extra.clone();
        let left = budget.saturating_sub(spent());
        let state = (&mut probes, &mut extra, &mut lines);
        let read = read_into(ctx, &m, &to, state, (mode, left));
        if !goes_on(ctx, &mut m, (read, &to), (&probes, &extra), live_now) {
            m.fresh_lines = lines;
            break;
        }
        m = decide(live, probes, &extra, m.measured_at)?;
        m.fresh_lines = lines;
    }
    Ok(m)
}
