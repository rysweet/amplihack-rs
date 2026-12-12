//! What a failed live re-read leaves to the cycle's decision, for `step` in
//! `live_fresh.rs`.
//!
//! Issue #3488: a live login with an active recorded block is known to have
//! no room, so the decision made with that block counted stands
//! ([`live_block_counted`]).
//!
//! Issue #3489: otherwise the cycle asks the question #3413 asks after a
//! failed probe in the hold: do the readings it already has show high use
//! ([`known_high_by`])? A held level at or above `--session-at` or
//! `--week-at`, an applicable peak, or a session projection that crosses
//! `--session-at` before the cycle's clock is evidence. With evidence the
//! cycle decides as for a live login at that threshold ([`on_evidence`]),
//! and a swap ends its line with the evidence. Without it the login is kept.
//! No read is made here and no figure is stored.

use super::super::super::cycle::Ctx;
use super::super::super::damp::high_use::{Evidence, known_high_by};
use super::super::super::decide::target::standing_block;
use super::super::super::decide::{Decision, Probed, Reading};
use super::super::super::fresh_msg;
use super::super::super::observe::{Measurement, Snap, decide_with};
use super::super::super::spend_blocks::window_reset::{lift, readings};
use super::forced::Why;
use super::{Basis, Outlook};
use crate::commands::profile::ProfileError;
use crate::commands::profile::name::ProfileName;

/// Issue #3488: whether the decision `m` made for this cycle counted an
/// active block in the ledger on the live login `name` as no room. This is
/// the same test as `decide_with` makes (`live_blocked`): a standing block on
/// a login that is not an overflow profile, after the blocks that `m`'s
/// readings show have reset are ended (issue #3505). A missing ledger means
/// no block; a ledger that cannot be read is an error, as it is for the
/// decision.
pub(super) fn live_block_counted(
    ctx: &Ctx,
    snap: &Snap,
    name: &ProfileName,
    t: i64,
    m: &Measurement,
) -> Result<bool, ProfileError> {
    if snap.decision_overflow().iter().any(|e| &e.name == name) {
        return Ok(false);
    }
    let Some(mut l) = ctx.rs.load_ledger()? else {
        return Ok(false);
    };
    if let Some((probe, probes)) = &m.probed {
        let read = readings(snap.measured_live(), probe, probes);
        lift(&mut l.overflow_blocked, read, m.measured_at, t);
    }
    Ok(standing_block(&l.overflow_blocked, name, t).is_some())
}

/// Issue #3489: the decision for `m` after a failed live re-read of `name`
/// at the cycle's clock `t`, when the readings the cycle already has show
/// high use, or `None` to keep the login. `stale` is the cached session and
/// week figures the step judged stale.
///
/// The evidence is #3413's, from the readings taken since the last swap (all
/// of them when the ledger records none) up to `t`, and the projection must
/// cross before `t`. The peaks come from the ledger's high water. A missing
/// ledger means no swap and no peaks; a ledger that cannot be read is an
/// error, as it is for the decision.
///
/// With evidence, the outlook puts the live login at the threshold the
/// evidence is for: session evidence raises the session figure to at least
/// `--session-at` (and to a higher held level), week evidence raises the week
/// figure to its level. The cycle is then decided again on the probes as
/// measured, as for any outlook (`affinity::with_outlook`):
///
/// - a swap: returned, and its line ends with the evidence;
/// - the ALERT, or its stay note: returned, as for a recorded block (#3488);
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
    let ledger = ctx.rs.load_ledger()?;
    let since = ledger.as_ref().and_then(|l| l.swapped_at);
    let high_water = ledger.map(|l| l.high_water).unwrap_or_default();
    let s = &ctx.settings;
    let since = since.unwrap_or(i64::MIN);
    let Some(evidence) = known_high_by(&ctx.live_series, &high_water, name, since, t, t, s) else {
        return Ok(None);
    };
    let at = f64::from(s.session_at);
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
        evidence: Some(evidence),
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
///   A recorded block keeps the decision (#3488); otherwise the login is
///   kept for the cycle and the next cycle reads again.
/// - A full reading read again for another reason: its figures stand as
///   evidence, as before #3774, so the decision made on them stands.
/// - Otherwise the rules of #3458, #3488 and #3489: a model week at
///   `--week-at` or a recorded block keeps the decision, high-use evidence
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
        if live_block_counted(ctx, snap, name, t, &m)? {
            return Ok(m);
        }
        kept(name, &mut m);
        return Ok(m);
    }
    let Some(stale) = stale else {
        return Ok(m);
    };
    let model_week = (m.probed.as_ref())
        .is_some_and(|(p, _)| p.windows.model_week_reached(ctx.settings.week_at));
    if model_week || live_block_counted(ctx, snap, name, t, &m)? {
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

/// Issue #3804: whether the re-read `new` repeats the stale probe `old`
/// (measured at `measured_at`): the same session and aggregate week figures
/// with the same observation time. A re-read with no observation time of its
/// own is never a repeat: it is a new reading of an idle login.
pub(super) fn repeats(old: &Probed, measured_at: i64, new: &Probed) -> bool {
    let figures = |p: &Probed| match p.reading {
        Reading::Measured { session, week } => {
            Some((session, p.windows.week.map_or(week, |w| w.used)))
        }
        _ => None,
    };
    let old_at = super::read_at(old, measured_at);
    old_at.is_some()
        && new.observed_at == old_at
        && figures(old).is_some()
        && figures(new) == figures(old)
}
