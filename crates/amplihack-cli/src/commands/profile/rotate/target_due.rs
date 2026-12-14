//! Issue #3691: whether a swap is due. A due swap is one the live login
//! needs: it has a standing recorded block (`Seen::live_blocked`), or the
//! decision moves it at its threshold (`Reason::Threshold`) or on its
//! projected session use (`Reason::Projected`). An upgrade, a plan-room
//! move, a failed-probe move and an overflow move are not due.
//!
//! The watch walk (`walk_due`) uses this to decide whether to read
//! candidates. It does not let the freshness gate take a target without a
//! read made for the swap (issue #3848).

use crate::commands::profile::rotate::decide::{Decision, Reason};
use crate::commands::profile::rotate::observe::Measurement;

/// Whether the swap `m` decided is due.
pub(in crate::commands::profile::rotate) fn due(m: &Measurement) -> bool {
    m.seen.live_blocked.is_some()
        || matches!(
            m.decision,
            Decision::Swap {
                reason: Reason::Threshold | Reason::Projected,
                ..
            }
        )
}
