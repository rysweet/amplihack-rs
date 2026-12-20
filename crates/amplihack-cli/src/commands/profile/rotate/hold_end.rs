//! What ended the post-swap hold for a swap made inside it on a failed live
//! probe, for the swap line.
//!
//! Issue #3728, point 13: the hold stops swaps between logins that can both
//! run. It never keeps a live login whose probe has failed
//! `FAILED_PROBE_LIMIT` times in a row: the failure is the event that ends
//! it, and no timer is added or shortened. A failed-probe swap inside the
//! hold records [`HoldEnd::ProbeFailed`], and its line names the failed
//! probe.
//!
//! Issue #3997: a limit event on the live login this cycle counts as no room
//! (E11), so the move off it is a threshold move on the normal target rules
//! and needs no cause here.

use super::super::decide::{Decision, Reading, Reason};
use super::super::settings::Settings;
use super::hold_stops;
use crate::commands::profile::name::ProfileName;

/// What ended the post-swap hold for a swap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HoldEnd {
    /// Issue #3728, point 13: the live probe failed this many times in a
    /// row, and the swap is the failed-probe swap.
    ProbeFailed { count: u32 },
}

/// The cycle's facts the cause is judged on.
pub struct Facts<'a> {
    /// The live probe as read.
    pub probe: &'a Reading,
    /// Consecutive failed live probes, including this cycle's.
    pub failed: u32,
    pub swapped_at: Option<i64>,
    pub now: i64,
}

/// The cause when `decision` is the failed-probe swap inside the hold on a
/// failed live probe ([`hold_stops`]). `None` otherwise.
pub fn cause(f: &Facts, decision: &Decision, s: &Settings) -> Option<HoldEnd> {
    let in_hold = *f.probe == Reading::Failed && hold_stops(f.failed, f.swapped_at, f.now, s);
    let failed_probe = matches!(
        decision,
        Decision::Swap {
            reason: Reason::FailedProbe,
            ..
        }
    );
    (in_hold && failed_probe).then_some(HoldEnd::ProbeFailed { count: f.failed })
}

/// The swap line's suffix for `end` on the login moved off, `from`; empty
/// when no cause was recorded.
pub fn suffix(end: Option<&HoldEnd>, from: &ProfileName) -> String {
    match end {
        Some(HoldEnd::ProbeFailed { count }) => {
            format!("; hold ended: live probe of {from} failed {count} times in a row")
        }
        None => String::new(),
    }
}

#[cfg(test)]
#[path = "tests_issue_3663_hold_end.rs"]
mod tests;
