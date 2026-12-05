//! Issue #3663: why a swap went ahead that the post-swap hold of a failed
//! live probe would otherwise have stopped. A step that meets its session
//! or week limit on the live plan login writes a block
//! (`step_block::note_limit_block`). That block counts as no room (E11), so
//! the failed-probe damping does not apply and the swap goes ahead on the
//! normal target rules. This module names that cause, so the swap line says
//! that a step's limit moved the rotator and not a reading.
//!
//! Only a standing block whose `kind` is `session_limit` or `week_limit`
//! is such a cause. A model limit writes no block. A spend or credit block,
//! a block with no kind and a block on a login that is not live record no
//! cause; their behaviour is unchanged.

use super::super::decide::target_msg::utc_minute;
use super::super::decide::{Decision, Reading, held};
use super::super::ledger::RotateLedger;
use super::super::settings::Settings;
use super::super::spend_blocks::{SESSION_LIMIT, WEEK_LIMIT, kind_label};
use super::FAILED_PROBE_LIMIT;
use crate::commands::profile::name::ProfileName;

/// What ended the post-swap hold for a swap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HoldEnd {
    /// A step's block on the live login: its `kind` token
    /// (`session_limit` or `week_limit`) and when it ends.
    StepLimit { kind: &'static str, until: i64 },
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
}

/// The cause when `decision` is a swap that the hold would have turned into
/// a stay on the raw live probe, and the live login has a standing step
/// block of a session or week limit. `None` otherwise.
pub fn by_step(f: &Facts, decision: &Decision, s: &Settings) -> Option<HoldEnd> {
    let would_hold = *f.probe == Reading::Failed
        && f.failed >= FAILED_PROBE_LIMIT
        && held(s.hold, f.swapped_at, f.now);
    if !would_hold || !matches!(decision, Decision::Swap { .. }) {
        return None;
    }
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
        None => String::new(),
    }
}
