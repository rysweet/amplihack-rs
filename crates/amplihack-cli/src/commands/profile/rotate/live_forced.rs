//! Issue #3774: the live login readings that are read again whatever their
//! age, for `step` in `live_fresh.rs`.
//!
//! Issue #3558 made a plan login whose stored reset has passed unknown, and
//! the cycle reads it again (`fresh_reread::passed`). The live login was
//! never given the same rule: the overflow policy uses a passed live reset
//! only to hold an overflow move, and the live step tested freshness only
//! for a `Measured` reading. A cached reading with the session at 100% is
//! `Exhausted`, so it reached the decision as current even when its reset
//! had passed. [`why`] names the three cases in which the live step now
//! reads the live login again before the decision is settled:
//!
//! - [`Why::Passed`]: a window at its threshold has a stated reset at or
//!   before the cycle's clock (`overflow::reset_passed`, the #3558 rule).
//!   The reading was taken in a window that has since ended.
//! - [`Why::Full`]: a cached (passive) reading shows the session, or the
//!   all-models week, at 100% and that window states no reset, so nothing
//!   says when the login has room. A direct reading taken in this cycle is
//!   not read again for this: a second request would only repeat it.
//! - [`Why::Switched`]: `profile switch` or `profile switch --none` ran
//!   since a cycle last read the live login (the ledger's `switch_reread`).
//!   This is an event, not a timer: the cycle's record clears the marker
//!   once a read for it succeeded (`cycle_record.rs`).
//!
//! The test is on the probe as measured, whichever writer cached it: the
//! status line, `profile usage`, a switch or the rotator. Nothing here
//! reads a login, makes a request or writes.

use super::super::super::cycle::Ctx;
use super::super::super::decide::{Probed, Reading};
use super::super::super::overflow::reset_passed;
use crate::commands::profile::ProfileError;

/// Why the live reading is read again this cycle, in order of weight: a
/// passed reset first, since it decides how a failed read is handled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Why {
    /// A window at its threshold has a reset at or before the clock.
    Passed,
    /// A window at 100% with no stated reset.
    Full,
    /// A switch since the last cycle that read the live login.
    Switched,
}

/// Why `probe`, the live login's reading, is read again at `t`, or `None`.
/// Only a reading with figures (`Measured` or `Exhausted`) is read again
/// here. Sets `ctx.switch_read` to the switch marker when there is one, so
/// a stored direct reading taken before the switch is not used in place of
/// the read (`stored::newer_direct`). A ledger that cannot be read is an
/// error, as it is for the decision.
pub(super) fn why(ctx: &mut Ctx, probe: &Probed, t: i64) -> Result<Option<Why>, ProfileError> {
    ctx.switch_read = None;
    if !matches!(
        probe.reading,
        Reading::Measured { .. } | Reading::Exhausted { .. }
    ) {
        return Ok(None);
    }
    let marker = ctx.rs.load_ledger()?.and_then(|l| l.switch_reread);
    ctx.switch_read = marker;
    Ok(if passed(ctx, probe, t) {
        Some(Why::Passed)
    } else if probe.passive && full_without_reset(probe) {
        Some(Why::Full)
    } else {
        marker.map(|_| Why::Switched)
    })
}

/// Issue #3558's rule for the live login: a window at its threshold whose
/// stated reset is at or before `t`.
pub(super) fn passed(ctx: &Ctx, probe: &Probed, t: i64) -> bool {
    reset_passed(&ctx.settings, &probe.reading, &probe.windows, t)
}

/// The session or the all-models week at 100% or more with no stated
/// reset. The window's own figure counts, else the reading's.
fn full_without_reset(probe: &Probed) -> bool {
    let (session, week) = match probe.reading {
        Reading::Measured { session, week } => (Some(session), Some(week)),
        Reading::Exhausted { session, week } => (session, week),
        _ => (None, None),
    };
    let w = &probe.windows;
    let full = |win: Option<super::super::super::decide::Win>, used: Option<f64>| {
        let used = win.map(|x| x.used).or(used);
        used.is_some_and(|u| u >= 100.0) && win.and_then(|x| x.resets_at).is_none()
    };
    full(w.session, session) || full(w.week, week)
}

/// After a re-read succeeded, the marker stays set for the cycle's record
/// to clear. When the read failed or no read could be made, it is kept for
/// a later cycle.
pub(super) fn not_read(ctx: &mut Ctx) {
    ctx.switch_read = None;
}
