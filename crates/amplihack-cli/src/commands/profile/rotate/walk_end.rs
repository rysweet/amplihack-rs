//! Issue #3728: why a watch cycle's walk of the candidates reads no further
//! (`walk_read.rs`): a read the endpoint refused, the cycle's deadline, or a
//! stop request. A file of its own for `walk_read.rs`'s line budget.

use crate::commands::profile::rotate::cycle::Ctx;
use crate::commands::profile::rotate::log::wake_msg::Unread;
use crate::commands::profile::rotate::measure::ProbeLabel;
use std::time::Instant;

/// Why the walk can read no further candidate: a read the endpoint refused,
/// the cycle's deadline (none in a stepped cycle), or a stop request, in
/// that order.
pub(super) fn end(ctx: &Ctx, refused: bool, deadline: Option<Instant>) -> Option<Unread> {
    if refused {
        Some(Unread::Refused)
    } else if deadline.is_some_and(|d| Instant::now() >= d) {
        Some(Unread::Deadline)
    } else {
        ctx.stopping().then_some(Unread::Stop)
    }
}

/// Whether a read's label says the usage endpoint refused it (HTTP 429).
/// A read declined under the login's own saved retry deadline sent no
/// request (`ProbeLabel::RetryHeld`): it says nothing new about the
/// endpoint, so the login is unknown and the walk goes on.
pub(super) fn refusal(label: ProbeLabel) -> bool {
    matches!(label, ProbeLabel::Http429 | ProbeLabel::RetryNotSaved)
}

/// The label of a candidate the walk did not reach and has no kept reading
/// for, when the walk ended early for `why`; `None` when it ended because
/// the decision was settled, which did not need the candidate.
pub(super) fn not_read(why: Unread) -> Option<ProbeLabel> {
    match why {
        Unread::Refused => Some(ProbeLabel::NotReadRefused),
        Unread::Deadline => Some(ProbeLabel::NotReadDeadline),
        Unread::Stop => Some(ProbeLabel::NotReadStop),
        Unread::Confirmed | Unread::Settled => None,
    }
}
