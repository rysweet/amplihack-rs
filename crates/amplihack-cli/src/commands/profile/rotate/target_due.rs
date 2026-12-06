//! Issue #3691: whether a swap is due. A due swap is one the live login
//! needs: it has a standing recorded block (`Seen::live_blocked`), or the
//! decision moves it at its threshold (`Reason::Threshold`) or on its
//! projected session use (`Reason::Projected`). An upgrade, a plan-room
//! move, a failed-probe move and an overflow move are not due.
//!
//! The freshness gate (`fresh::settle_timed`) lets a due swap take a target
//! whose confirming read is unknown on the reading the decision used, under
//! issue #2820's bounds (`target_confirm::Facts::swap_due`).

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
