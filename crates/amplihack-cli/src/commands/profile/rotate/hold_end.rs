//! What ended the post-swap hold for a swap made inside it on a failed live
//! probe, for the swap line.
//!
//! Issue #3728, point 13: the hold stops swaps between logins that can both
//! run. It never keeps a live login whose probe has failed
//! `FAILED_PROBE_LIMIT` times in a row, or whose session or week limit a
//! step has recorded: the failure or the record is the event that ends it,
//! and no timer is added or shortened. A failed-probe swap inside the hold
//! records [`HoldEnd::ProbeFailed`], and its line names the failed probe.
//!
//! Issue #3663: a step that meets its session or week limit on the live plan
//! login writes a block (`step_block::note_limit_block`). That block counts
//! as no room (E11), so the move off the login is a threshold move on the
//! normal target rules, and its line says that a step's limit moved the
//! rotator and not a reading ([`HoldEnd::StepLimit`]). A swap that also
//! carries high-use evidence from a reading records no step cause: the
//! reading would have moved the rotator on its own. Only a standing block
//! whose `kind` is `session_limit` or `week_limit` is such a cause. A model
//! limit writes no block. A spend or credit block, a block with no kind and
//! a block on a login that is not live record no step cause.

use super::super::decide::target_msg::utc_minute;
use super::super::decide::{Decision, Reading, Reason};
use super::super::ledger::RotateLedger;
use super::super::settings::Settings;
use super::super::spend_blocks::{SESSION_LIMIT, WEEK_LIMIT, kind_label};
use super::hold_stops;
use crate::commands::profile::name::ProfileName;

/// What ended the post-swap hold for a swap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HoldEnd {
    /// A step's block on the live login: its `kind` token
    /// (`session_limit` or `week_limit`) and when it ends.
    StepLimit { kind: &'static str, until: i64 },
    /// Issue #3728, point 13: the live probe failed this many times in a
    /// row, and the swap is the failed-probe swap.
    ProbeFailed { count: u32 },
}

/// The cycle's facts the cause is judged on.
pub struct Facts<'a> {
    pub ledger: Option<&'a RotateLedger>,
    /// The live plan login, when one is measured and is not an overflow
    /// profile.
    pub live: Option<&'a ProfileName>,
    /// The live probe as read, before E11 makes a blocked login no room.
    pub probe: &'a Reading,
    /// Consecutive failed live probes, including this cycle's.
    pub failed: u32,
    pub swapped_at: Option<i64>,
    pub now: i64,
    /// High-use evidence from a reading stands behind the swap
    /// (`Seen::failed_probe_use`).
    pub evidence: bool,
}

/// The cause when `decision` is a swap inside the hold on a failed live
/// probe ([`hold_stops`]): a step's standing session or week block on the
/// live login when no reading's high-use evidence stands behind the swap,
/// else the failed probe itself for the failed-probe swap. `None` otherwise.
pub fn cause(f: &Facts, decision: &Decision, s: &Settings) -> Option<HoldEnd> {
    let in_hold = *f.probe == Reading::Failed && hold_stops(f.failed, f.swapped_at, f.now, s);
    let Decision::Swap { reason, .. } = decision else {
        return None;
    };
    if !in_hold {
        return None;
    }
    let step = || {
        let b = f.ledger?.overflow_blocked.get(f.live?.as_str())?;
        let kind = match b.kind.as_deref() {
            Some(SESSION_LIMIT) => SESSION_LIMIT,
            Some(WEEK_LIMIT) => WEEK_LIMIT,
            _ => return None,
        };
        (f.now < b.until).then_some(HoldEnd::StepLimit {
            kind,
            until: b.until,
        })
    };
    let probe =
        (*reason == Reason::FailedProbe).then_some(HoldEnd::ProbeFailed { count: f.failed });
    (!f.evidence).then(step).flatten().or(probe)
}

/// The swap line's suffix for `end` on the login moved off, `from`; empty
/// when no cause was recorded.
pub fn suffix(end: Option<&HoldEnd>, from: &ProfileName) -> String {
    match end {
        Some(HoldEnd::StepLimit { kind, until }) => format!(
            "; hold ended: a step hit the {} on {from}, blocked until {}, not a reading",
            kind_label(kind),
            utc_minute(*until)
        ),
        Some(HoldEnd::ProbeFailed { count }) => {
            format!("; hold ended: live probe of {from} failed {count} times in a row")
        }
        None => String::new(),
    }
}

#[cfg(test)]
#[path = "tests_issue_3663_hold_end.rs"]
mod tests;
