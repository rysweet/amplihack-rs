//! Issue #3537: the blocks the auto-switch readers act on, with a step's
//! block on a plan login treated as ended once a stored reading shows room.
//!
//! The rotator's cycle ends such a block once a reading taken after the
//! block's `at` shows both windows below 100% (`spend_blocks::window_reset`).
//! On a host with no running rotator no cycle runs, and a spend limit that
//! stated no reset blocks the login until the first of next month. So the
//! auto-switch readers (the takeover check, the selection's blocked list and
//! the earliest block end a step's wait reads) apply the same test
//! (`window_reset::room_seen`) to the reading of the login in `usage.json`,
//! which Claude's status line and `profile usage` record. That reading ends
//! the block when:
//!
//! - its source is the status line or a direct read; a usage-limit failure
//!   never ends a block;
//! - it was observed after the block's `at` and no later than `now`;
//! - its five-hour and seven-day windows are both present, accepted by the
//!   bounds rule every reader of the file uses (`usage::plausible`), and
//!   below 100%. The week is the larger of the seven-day window and every
//!   model's week whose reset is still ahead, as the cycle reads a week.
//!
//! Read-only. The readers treat the block as ended for their own decision,
//! rewrite no ledger and write no line. Where a rotator runs, its next cycle
//! removes the block with its one line; on a host with none, the block stays
//! in the ledger, and in `profile status`, until its `until`. A settings
//! file, kinds, ledger or `usage.json` that cannot be read leaves every
//! block standing. Blocks with no kind, blocks of a kind this binary does
//! not know, and blocks on a login that is not a plan login are unchanged.

use super::super::ledger::{OverflowBlock, RotateLedger, active_blocks};
use super::super::spend_blocks::window_reset::{Room, room_seen, step_written};
use crate::commands::profile::auto_switch::kit::{
    Reading, ReadingSource, State, Window, plausible,
};
use crate::commands::profile::name::ProfileName;
use std::collections::BTreeMap;
use std::path::Path;

/// The blocks of `ledger` in force at `now`, less each step's block on a
/// plan login that the login's reading in `usage.json` under `root` shows
/// has ended. `not_plan` gives every login that is not a plan login (the
/// overflow order and the API-key profiles), and is asked only when a
/// step's block stands; `None` from it leaves every block standing.
pub(crate) fn standing_blocks(
    root: &Path,
    ledger: &RotateLedger,
    not_plan: impl FnOnce() -> Option<Vec<ProfileName>>,
    now: i64,
) -> BTreeMap<String, OverflowBlock> {
    let mut blocks = active_blocks(ledger, now);
    let step: Vec<String> = blocks
        .iter()
        .filter(|(_, b)| step_written(b))
        .map(|(n, _)| n.clone())
        .collect();
    if step.is_empty() {
        return blocks;
    }
    let Some(not_plan) = not_plan() else {
        return blocks;
    };
    let Some(state) = State::new(root).ok() else {
        return blocks;
    };
    let (Ok(hosts), Ok(usage)) = (state.load_ledger(), state.try_load_usage()) else {
        return blocks;
    };
    for n in step {
        if not_plan.iter().any(|p| p.as_str() == n) {
            continue;
        }
        let ended = usage
            .accounts
            .get(hosts.account_in(&n))
            .and_then(|r| room_of(r, now))
            .zip(blocks.get(&n))
            .is_some_and(|(room, b)| room_seen(b, &room).is_some());
        if ended {
            blocks.remove(&n);
        }
    }
    blocks
}

/// What stored reading `r` shows, for `room_seen`; `None` for a usage-limit
/// failure, a reading stamped after `now`, or one without both windows.
fn room_of(r: &Reading, now: i64) -> Option<Room> {
    if r.source == ReadingSource::UsageLimitFailure || r.observed_at > now {
        return None;
    }
    let used = |w: Option<Window>| {
        w.and_then(|w| plausible(w.used_percentage, w.resets_at, now))
            .map(|w| w.used_percentage)
    };
    let session = used(r.five_hour)?;
    let week = r
        .week_models
        .iter()
        .filter(|m| m.resets_at.is_some_and(|at| at > now) && m.used_percentage.is_finite())
        .map(|m| m.used_percentage)
        .fold(used(r.seven_day)?, f64::max);
    Some(Room {
        at: r.observed_at,
        session: [Some(session); 2],
        week: [Some(week); 2],
        spend_limit: false,
    })
}
