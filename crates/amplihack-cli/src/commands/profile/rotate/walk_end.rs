//! Issue #3728: why a watch cycle's walk of the candidates reads no further
//! (`walk_read.rs`): the cycle's deadline, a stop request, or, issue #3962,
//! a live login that answered HTTP 429 and may stay. Another read the
//! endpoint refused does not end the walk; the 429 is that login's own. A
//! file of its own for `walk_read.rs`'s line budget.

use crate::commands::profile::rotate::cycle::Ctx;
use crate::commands::profile::rotate::log::wake_msg::Unread;
use crate::commands::profile::rotate::measure::ProbeLabel;
use std::time::Instant;

/// Why the walk can read no further candidate: the live login stays on its
/// 429 (`stays`, `walk_due::stays_on_429`), the cycle's deadline (none in a
/// stepped cycle), or a stop request, in that order.
pub(super) fn end(ctx: &Ctx, stays: bool, deadline: Option<Instant>) -> Option<Unread> {
    if stays {
        Some(Unread::LiveRefused)
    } else if deadline.is_some_and(|d| Instant::now() >= d) {
        Some(Unread::Deadline)
    } else {
        ctx.stopping().then_some(Unread::Stop)
    }
}

/// The label of a candidate the walk did not reach and has no kept reading
/// for, when the walk ended early for `why`; `None` when it ended because
/// the decision was settled, which did not need the candidate.
pub(super) fn not_read(why: Unread) -> Option<ProbeLabel> {
    match why {
        Unread::LiveRefused => Some(ProbeLabel::NotReadRefused),
        Unread::Deadline => Some(ProbeLabel::NotReadDeadline),
        Unread::Stop => Some(ProbeLabel::NotReadStop),
        Unread::Confirmed | Unread::Settled => None,
    }
}
