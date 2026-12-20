//! Issue #3691: whether a swap is due. A due swap is one the live login
//! needs: it has a limit event this cycle (`Seen::live_limited`), its read
//! failed with evidence of no room (`Seen::live_no_room`, #3994), or the
//! decision moves it at its threshold (`Reason::Threshold`) or on its
//! projected session use (`Reason::Projected`). An upgrade, a plan-room
//! move, a failed-probe move and an overflow move are not due.
//!
//! The watch walk (`walk_due`) uses this to decide whether to read
//! candidates. It does not let the freshness gate take a target without a
//! read made for the swap (issue #3848).
//!
//! [`cannot_run`] is narrower: the live login cannot run at all. Only then
//! does the gate keep the #2820 move onto a target whose read failed, by
//! the maintainer's ruling on #3848.

use crate::commands::profile::rotate::decide::{Decision, Reading, Reason};
use crate::commands::profile::rotate::observe::Measurement;

/// Whether the swap `m` decided is due.
pub(in crate::commands::profile::rotate) fn due(m: &Measurement) -> bool {
    m.seen.live_limited.is_some()
        || m.seen.live_no_room.is_some()
        || matches!(
            m.decision,
            Decision::Swap {
                reason: Reason::Threshold | Reason::Projected,
                ..
            }
        )
}

/// Whether the live login of `m` cannot run: it has a limit event this
/// cycle (`Seen::live_limited`), no room after a failed read
/// (`Seen::live_no_room`), or the reading
/// the decision used shows a window at 100% (an exhausted reading, or a
/// session or week figure of 100 or more). A login at its threshold below
/// 100% can still run. The caller leaves out a live credit login, whose move
/// off keeps the rules of issue #3728.
pub(in crate::commands::profile::rotate) fn cannot_run(m: &Measurement) -> bool {
    let full = match m.live {
        Reading::Exhausted { .. } => true,
        Reading::Measured { session, week } => session >= 100.0 || week >= 100.0,
        Reading::Failed => false,
    };
    full || m.seen.live_limited.is_some() || m.seen.live_no_room.is_some()
}
