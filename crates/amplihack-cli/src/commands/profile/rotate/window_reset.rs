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
//!
//! Issue #3277: a `spend_limit` or `credit_limit` block a step wrote on a
//! credit login (a profile in the overflow order) also ends once a reading
//! of that login, taken after the block's `at`, shows both its session and
//! its week below 100%, in the window figures and in the reading's own
//! figures, and the probe saw no spend limit ([`contradicted`]). A credit
//! login spends credits only once one of its windows is full (#3504), so
//! while both have room no spend or credit limit can be what refused it: the
//! block is on the wrong login. No reset time is compared, because credit
//! logins of one organisation can share a reset. A credit login with a full
//! window keeps its block. A plan login's spend block is not ended here: its
//! probe cannot see an individual spend limit, so a reading with room says
//! nothing about it. Only a login that was not live when the block was
//! written qualifies: another login is live and became live at or before
//! the block's `at` (`lift_contradicted`). Blocks with no kind, of an unknown kind or with an
//! API-key reason are never ended. The ended block is moved back and pruned
//! as above, with its own log line (`msg::block_contradicted`).

use super::super::cycle::Ctx;
use super::super::decide::{Probed, Reading, Win};
use super::super::fresh::taken_at;
use super::super::ledger::RotateLedger;
use super::super::log::{Sink, msg};
use super::super::observe::{Probes, Snap};
use super::{CREDIT_LIMIT, OverflowBlock, SESSION_LIMIT, SPEND_LIMIT, WEEK_LIMIT, prune_blocks};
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

/// Issue #3277: when `p`, a reading of the credit login `b` is on, shows
/// that login has room in both windows, so a spend or credit limit cannot be
/// what refused it: the time the reading was taken. `None` when it does
/// not, and always for a block a step did not write for a spend or credit
/// limit.
pub(in crate::commands::profile::rotate) fn contradicted(
    b: &OverflowBlock,
    p: &Probed,
    measured_at: i64,
) -> Option<i64> {
    let kind = b.kind.as_deref()?;
    if !(kind == SPEND_LIMIT || kind == CREDIT_LIMIT) || b.reason != SPEND_LIMIT || p.spend_limit {
        return None;
    }
    let read = taken_at(p, measured_at, None).filter(|r| *r > b.at)?;
    let room = |used: f64| (0.0..100.0).contains(&used);
    let win_room = |w: Option<Win>| w.is_some_and(|w| room(w.used));
    let (session, week) = figures(&p.reading);
    (win_room(p.windows.session)
        && win_room(p.windows.week)
        && session.is_some_and(room)
        && week.is_some_and(room))
    .then_some(read)
}

/// Issue #3277: ends each standing block in `blocks` on one of the credit
/// logins `credit` that a reading in `readings` contradicts
/// ([`contradicted`]), at the cycle's clock `now`, as [`lift`] ends a block,
/// and returns those logins.
///
/// `live` is the ledger's live login and when it became live (`since`). Only a
/// block on a login that was not live when the block was written is ended:
/// another login is live now and has been since the block's `at` or before.
/// A block on the live login, or one written before the last swap, is kept,
/// because then the login may have been the one refused. That also keeps a
/// block the rotator has just moved off from being ended on the next cycle,
/// which would move it straight back.
pub(in crate::commands::profile::rotate) fn lift_contradicted<'a>(
    blocks: &mut BTreeMap<String, OverflowBlock>,
    readings: impl IntoIterator<Item = (&'a ProfileName, &'a Probed)>,
    credit: &[ProfileName],
    live: Option<(&str, i64)>,
    measured_at: i64,
    now: i64,
) -> Vec<ProfileName> {
    let mut ended = Vec::new();
    for (name, p) in readings {
        if !credit.contains(name) {
            continue;
        }
        let elsewhere = |at: i64| live.is_some_and(|(l, since)| l != name.as_str() && since <= at);
        let Some(b) = blocks.get_mut(name.as_str()) else {
            continue;
        };
        if now >= b.until || b.at >= now || !elsewhere(b.at) {
            continue;
        }
        let Some(read) = contradicted(b, p, measured_at) else {
            continue;
        };
        b.until = read.min(now).max(b.at.saturating_add(1));
        ended.push(name.clone());
    }
    ended
}

/// The credit logins of `snap`'s decision, by name (issue #3277).
pub(in crate::commands::profile::rotate) fn credit_logins(snap: &Snap) -> Vec<ProfileName> {
    snap.decision_overflow()
        .into_iter()
        .map(|e| e.name)
        .collect()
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
    let credit = credit_logins(snap);
    let read = readings(live, probe, probes);
    let live = l.live.clone().zip(l.since);
    let live = live.as_ref().map(|(n, at)| (n.as_str(), *at));
    let contra = lift_contradicted(&mut l.overflow_blocked, read, &credit, live, measured_at, t);
    for name in &contra {
        out.emit(t, &msg::block_contradicted(name));
    }
    if ended.is_empty() && contra.is_empty() {
        return Ok((l, false));
    }
    prune_blocks(&mut l, t);
    Ok((l, true))
}

#[cfg(test)]
#[path = "tests_issue_3505.rs"]
mod tests_issue_3505;

#[cfg(test)]
#[path = "tests_issue_3277.rs"]
mod tests_issue_3277;
