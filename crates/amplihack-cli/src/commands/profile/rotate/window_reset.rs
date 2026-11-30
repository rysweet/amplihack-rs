//! Issue #3505: a block a failed agent step wrote for a session or week limit
//! ends as soon as a reading of that login, taken after the block was
//! written, shows that the window it was written for has reset.
//!
//! The step holds its block to the reset the limit message stated, cut to the
//! kind's window (`step_block::bounded`). That end can lie past the window's
//! real reset, and until this change the rotator kept such a login out of
//! rotation until then, whatever later readings of it showed. A reading shows
//! the window has reset when, for the window of the block's kind
//! ([`reset_seen`]):
//!
//! - it was taken after the block's `at` (`fresh::taken_at`, so a last good
//!   reading standing in for a failed probe, and a read that is unknown or
//!   still running, never counts);
//! - the window resets more than one window length after `at`. The window
//!   open when the limit was met began at or before `at`, so it resets no
//!   later than `at` plus its length; a later reset belongs to a window that
//!   began after `at`;
//! - the window, and the reading's own figure for it, are below 100%, so a
//!   rounded reset, or a passive reading that kept the old figures, cannot end
//!   a block on a window that is still full.
//!
//! No clock is read but the reading's own figures and the block's `at`. A
//! spend or credit block, a block that states no kind (every block written
//! before #3505, and every block the rotator writes itself) and a block of a
//! kind this binary does not know are never ended here: the `/usage` probe
//! cannot see an individual spend limit.
//!
//! An ended block is not removed here. Its `until` moves back to when the
//! reading was taken, never later than the cycle's clock and never to `at` or
//! before ([`lift`]), so every reader that asks whether a block stands
//! (`now < until`) sees it ended in the same cycle, and `prune_blocks`
//! removes it. The decision ends blocks on the ledger it loads
//! (`observe::decide_with`); the cycle ends them again under the lock, on the
//! ledger it saves and with the readings it acts on, and writes one log line
//! for each ([`lift_locked`]). A removed entry cannot be removed twice, so the
//! line is written once.

use super::super::cycle::Ctx;
use super::super::decide::{Probed, Reading, Win};
use super::super::fresh::taken_at;
use super::super::ledger::RotateLedger;
use super::super::log::{Sink, msg};
use super::super::observe::{Probes, Snap};
use super::{OverflowBlock, SESSION_LIMIT, WEEK_LIMIT, prune_blocks};
use crate::commands::profile::ProfileError;
use crate::commands::profile::limit_wait::plan::window;
use crate::commands::profile::name::ProfileName;
use crate::commands::recipe::run::limit_patterns::LimitKind;
use std::collections::BTreeMap;

/// When `p`, a reading of the login `b` is on, shows that the window `b` was
/// written for has reset: the time the reading was taken. `measured_at` is
/// when the cycle measured, the time of a reading made in it. `None` when the
/// reading does not show it, and always for a block that is not a session or
/// week block.
pub(in crate::commands::profile::rotate) fn reset_seen(
    b: &OverflowBlock,
    p: &Probed,
    measured_at: i64,
) -> Option<i64> {
    let (session, week) = figures(&p.reading);
    let (win, figure, kind): (Option<Win>, _, _) = match b.limit() {
        SESSION_LIMIT => (p.windows.session, session, LimitKind::Session),
        WEEK_LIMIT => (p.windows.week, week, LimitKind::Weekly),
        _ => return None,
    };
    let read = taken_at(p, measured_at, None).filter(|r| *r > b.at)?;
    let (win, length) = (win?, window(kind)?);
    let room = |used: f64| (0.0..100.0).contains(&used);
    let new_window = win
        .resets_at
        .is_some_and(|r| r > b.at.saturating_add(length));
    (new_window && room(win.used) && figure.is_some_and(room)).then_some(read)
}

/// The session and week figures of a reading as the decision reads them; the
/// week is the largest of the all-models and per-model weeks.
fn figures(r: &Reading) -> (Option<f64>, Option<f64>) {
    match *r {
        Reading::Measured { session, week } => (Some(session), Some(week)),
        Reading::Exhausted { session, week } => (session, week),
        Reading::Failed => (None, None),
    }
}

/// Ends each standing block in `blocks` that a reading of its login in
/// `readings` shows has reset ([`reset_seen`]), at the cycle's clock `now`,
/// and returns those logins with the limit each block was written for.
///
/// The new end is when the reading was taken, or `now` when that is earlier,
/// and is always after the block's `at`, so the ledger still loads. A block
/// recorded at or after `now` is left as it is.
pub(in crate::commands::profile::rotate) fn lift<'a>(
    blocks: &mut BTreeMap<String, OverflowBlock>,
    readings: impl IntoIterator<Item = (&'a ProfileName, &'a Probed)>,
    measured_at: i64,
    now: i64,
) -> Vec<(ProfileName, String)> {
    let mut ended = Vec::new();
    for (name, p) in readings {
        let Some(b) = blocks.get_mut(name.as_str()) else {
            continue;
        };
        if now >= b.until || b.at >= now {
            continue;
        }
        let Some(read) = reset_seen(b, p, measured_at) else {
            continue;
        };
        b.until = read.min(now).max(b.at.saturating_add(1));
        ended.push((name.clone(), b.limit().to_string()));
    }
    ended
}

/// The readings a cycle decided on: the live login's, under `live`, and each
/// candidate's.
pub(in crate::commands::profile::rotate) fn readings<'a>(
    live: Option<&'a ProfileName>,
    probe: &'a Probed,
    probes: &'a [(ProfileName, Probed)],
) -> impl Iterator<Item = (&'a ProfileName, &'a Probed)> {
    live.map(|n| (n, probe))
        .into_iter()
        .chain(probes.iter().map(|(n, p)| (n, p)))
}

/// The ledger a cycle saves, loaded under the lock at `t`, with every block
/// that the readings the cycle acts on (`probed`, measured from
/// `measured_at`, the live login's being `snap`'s) show has reset ended and
/// pruned, and one log line for each. `true` when one was ended, so the
/// cycle saves the ledger before any swap.
pub(in crate::commands::profile::rotate) fn lift_locked(
    ctx: &Ctx,
    out: &mut Sink,
    snap: &Snap,
    probed: Option<&Probes>,
    measured_at: i64,
    t: i64,
) -> Result<(RotateLedger, bool), ProfileError> {
    let mut l = ctx.rs.load_ledger()?.unwrap_or_default();
    let Some((probe, probes)) = probed else {
        return Ok((l, false));
    };
    let live = snap.measured_live();
    let ended = lift(
        &mut l.overflow_blocked,
        readings(live, probe, probes),
        measured_at,
        t,
    );
    for (name, limit) in &ended {
        out.emit(t, &msg::block_window_reset(name, limit));
    }
    if ended.is_empty() {
        return Ok((l, false));
    }
    prune_blocks(&mut l, t);
    Ok((l, true))
}

#[cfg(test)]
#[path = "tests_issue_3505.rs"]
mod tests_issue_3505;
