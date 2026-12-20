//! What a login with no room this cycle means to the overflow rule (issues
//! #1606, #2890, #3997): what a plan login with no room contributes in place
//! of its own reading, and the API-key profile's spend-limit reading.

use super::super::decide::{Reading, Windows};
use super::OverflowInput;
use crate::commands::profile::name::ProfileName;
use std::collections::BTreeSet;

/// The reading and windows a plan login with no room this cycle (a limit
/// event, a call not accepted, or no way back) contributes in place of its
/// own (issue #2890).
///
/// A limit a step met is invisible to the `/usage` probe until it reads the
/// login again, so such a login can read as healthy and the rules would keep
/// it live or move work onto it. This is a substitution on one input, not a
/// new branch: `Exhausted` with no figures is the value `needs_swap`,
/// `target::fit`, `plan_room::has_room` and `plan_room::has_room_under`
/// already treat as "no room", and `Probed::excluded` (issue #2218) already
/// uses it for a login that is never read. The windows are blanked so that
/// the login's own reset cannot shorten the overflow gate through `regains`:
/// a login that cannot spend says nothing about when plan capacity returns.
///
/// `unknown` is left as read here, for the log (`log::Shown`). The event is
/// positive evidence that this login cannot be used, not an unread probe, so
/// it must not hold the per-token tiers back: the overflow decision clears
/// `unknown` on its own copy of such a plan candidate and leaves such logins
/// out of the skipped and declined ones ([`known`], issue #3494). Issue
/// #3538: a plan login whose probe failed is likewise not unknown when its
/// newest stored reading shows a window full until a stated reset still
/// ahead; the decision counts it full before this rule runs
/// (`target_seen::stored_full`).
pub(crate) fn no_room() -> (Reading, Windows) {
    let exhausted = Reading::Exhausted {
        session: None,
        week: None,
    };
    (exhausted, Windows::default())
}

/// The names in `names` with room this cycle as far as `no_room` knows: a
/// login in `no_room` is known to have none, so it is never unknown to the
/// overflow decision, whether it was skipped, declined or read (issue #3494).
pub(crate) fn known<'a>(
    names: &'a [ProfileName],
    no_room: &'a BTreeSet<ProfileName>,
) -> impl Iterator<Item = &'a ProfileName> {
    names.iter().filter(move |n| !no_room.contains(*n))
}

/// Issue #3627: whether a spend-limit reading (`spend_limit`) on `c` counts.
/// It counts only on the API-key profile `platform`. On a credit login it is
/// not a limit: only a call not accepted is.
pub(crate) fn key_spent(
    c: &ProfileName,
    spend_limit: bool,
    platform: Option<&ProfileName>,
) -> bool {
    spend_limit && Some(c) == platform
}

/// Issue #3997: the API-key profile `platform` when this cycle's reading of
/// it shows a spend limit ([`key_spent`]), live (`live_over`) or a candidate
/// in `order`. It has no room for this cycle only; nothing is stored.
pub(crate) fn key_spent_now(
    i: &OverflowInput<'_>,
    order: &[&ProfileName],
    platform: Option<&ProfileName>,
    live_over: bool,
) -> Vec<ProfileName> {
    let spent = |c: &ProfileName, spend_limit: bool| key_spent(c, spend_limit, platform);
    let mut names = Vec::new();
    if let Some(live) = i.live_name
        && live_over
        && spent(live, i.live.spend_limit)
    {
        names.push(live.clone());
    }
    for &o in order {
        if Some(o) == i.live_name {
            continue;
        }
        if i.candidates
            .iter()
            .any(|c| &c.name == o && spent(o, c.spend_limit))
        {
            names.push(o.clone());
        }
    }
    names
}
