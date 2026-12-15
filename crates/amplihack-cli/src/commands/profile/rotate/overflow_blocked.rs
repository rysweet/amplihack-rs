//! What an active spend block means to the overflow rule (issues #1606,
//! #2890): whether a block is still in force, what a blocked plan login
//! contributes in place of its own reading.

use super::super::decide::target::standing_block;
use super::super::decide::{Reading, Windows};
use super::super::ledger::OverflowBlock;
use super::OverflowInput;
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

/// Issue #3627: whether a spend-limit reading (`spend_limit`) on `c` counts.
/// It counts only on the API-key profile `platform`. On a credit login it is
/// not a limit: only a declined call is.
pub(crate) fn key_spent(
    c: &ProfileName,
    spend_limit: bool,
    platform: Option<&ProfileName>,
) -> bool {
    spend_limit && Some(c) == platform
}

/// The spend blocks the overflow decision adds this cycle (issue #3627): a
/// spend-limit reading counts only on the API-key profile `platform`
/// ([`key_spent`]), live (`live_over`) or a candidate in `order`, and only
/// when no block stands on it already.
pub(crate) fn key_blocks(
    i: &OverflowInput<'_>,
    order: &[&ProfileName],
    platform: Option<&ProfileName>,
    live_over: bool,
) -> Vec<ProfileName> {
    let spent = |c: &ProfileName, spend_limit: bool| key_spent(c, spend_limit, platform);
    let mut blocks = Vec::new();
    if let Some(live) = i.live_name
        && live_over
        && !active(i.blocks, live, i.now)
        && spent(live, i.live.spend_limit)
    {
        blocks.push(live.clone());
    }
    for &o in order {
        if Some(o) == i.live_name || active(i.blocks, o, i.now) {
            continue;
        }
        if i.candidates
            .iter()
            .any(|c| &c.name == o && spent(o, c.spend_limit))
        {
            blocks.push(o.clone());
        }
    }
    blocks
}
