//! What an active spend block means to the overflow rule (issues #1606,
//! #2890): whether a block is still in force, what a blocked plan login
//! contributes in place of its own reading, and when a live credit login's
//! full session window calls for one (issue #3504).

use super::super::decide::target::standing_block;
use super::super::decide::{Probed, Reading, Windows};
use super::super::ledger::OverflowBlock;
use crate::commands::profile::name::ProfileName;
use std::collections::BTreeMap;

/// Whether `name` has a spend block still in force at `now`, by the
/// decision's one test of a standing block (`target::standing_block`).
pub(crate) fn active(
    blocks: &BTreeMap<String, OverflowBlock>,
    name: &ProfileName,
    now: i64,
) -> bool {
    standing_block(blocks, name, now).is_some()
}

/// The reading and windows a plan login with an active spend block
/// contributes in place of its own (issue #2890).
///
/// A spend limit is invisible to the `/usage` probe, so such a login reads
/// as healthy and the rules would keep it live or move work onto it. This is
/// a substitution on one input, not a new branch: `Exhausted` with no figures
/// is the value `needs_swap`, `target::fit`, `plan_room::has_room` and
/// `plan_room::has_room_under` already treat as "no room", and
/// `Probed::excluded` (issue #2218) already uses it for a login that is never
/// read. The windows are blanked so that the blocked login's own reset cannot
/// shorten the overflow gate through `regains`: a login that cannot spend
/// says nothing about when plan capacity returns.
///
/// `unknown` is left as read here, for the log (`log::Shown`). The block is
/// positive evidence that this login cannot be used, not an unread probe, so
/// it must not hold the per-token tiers back: the overflow decision clears
/// `unknown` on its own copy of a blocked plan candidate and leaves blocked
/// logins out of the skipped and declined ones ([`unblocked`], issue #3494).
/// Issue #3538: a plan login with no block whose probe failed is likewise
/// not unknown when its newest stored reading shows a window full until a
/// stated reset still ahead; the decision counts it full before this rule
/// runs (`target_seen::stored_full`).
pub(crate) fn no_room() -> (Reading, Windows) {
    let exhausted = Reading::Exhausted {
        session: None,
        week: None,
    };
    (exhausted, Windows::default())
}

/// The names in `names` with no spend block in force at `now`: a login with
/// a block is known to have no room, so it is never unknown to the overflow
/// decision, whether it was skipped, declined or read (issue #3494).
pub(crate) fn unblocked<'a>(
    names: &'a [ProfileName],
    blocks: &'a BTreeMap<String, OverflowBlock>,
    now: i64,
) -> impl Iterator<Item = &'a ProfileName> {
    names.iter().filter(move |n| !active(blocks, n, now))
}

/// Issue #3504: whether the live credit login's session window is full.
///
/// A credit-backed login spends credits once its session window is used up,
/// and Claude Code meets its individual spend limit there. The `/usage` probe
/// cannot see that limit (see `step_block`), but it does read the session
/// window on every cycle, so a full window is the evidence the rotator has.
///
/// The figure is read as `overflow_capacity::regains` reads it: the
/// reading's own for `Measured`, the session window's for `Exhausted`, whose
/// fields are for display only. A failed probe never counts. A window whose
/// stated reset is not after `now` has started again, so it does not count
/// either. 100 is the figure `target::fit` already treats as full.
pub(crate) fn session_full(p: &Probed, now: i64) -> bool {
    let used = match p.reading {
        Reading::Failed => None,
        Reading::Measured { session, .. } => Some(session),
        Reading::Exhausted { .. } => p.windows.session.map(|w| w.used),
    };
    let reset = p.windows.session.and_then(|w| w.resets_at);
    used.is_some_and(|u| u >= 100.0) && reset.is_none_or(|r| now < r)
}
