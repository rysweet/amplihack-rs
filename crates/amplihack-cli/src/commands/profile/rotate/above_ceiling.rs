//! Issue #3860: the move off a live plan login onto a plan login above
//! `--target-week-max`.
//!
//! The maintainer's order, first to last: a plan login under the ceiling
//! with session room; a plan login above the ceiling with session room and
//! both windows below 100%, the one with the most room; a credit login or
//! the API key, as the overflow rules choose them. Credits are the fallback
//! only when all weekly plan capacity is used. The overflow rule holds every
//! per-token tier for such a login (`overflow_near::above_room`), so the
//! decision before this pass ends in the ALERT where it would have moved
//! onto credits.
//!
//! [`last_resort`] runs once at the end of `affinity::decide`, on its final
//! verdict, so every decision made through `observe_decide::decide_with` on
//! the live reading as measured sees it: the cycle, a dry run, the freshness
//! gate's decision made again and the revalidation. The decision on the
//! issue #2211 outlook (`affinity::outlook`) does not: a projected session is
//! clamped to 100%, which would read here as a spent live login while the
//! measured one still has room. It changes a verdict only when all of these
//! hold:
//!
//! - the verdict is the ALERT: no other pass, credits included, made a move;
//!   or, issue #3885, a stay the #3689 rule made off a live login whose
//!   named model week counts (`Verdict::model_held`), read as off a spent
//!   login, since it has no room for that model;
//! - the live login is a plan login, not an overflow login;
//! - the live login is due to move and does not hold the per-token tiers on
//!   its own account: it has no room as measured (a standing block, a window
//!   at 100%, or an exhausted, excluded or ended-owner reading, or a spend
//!   limit on a known reading), or it has a reading and is not room for the
//!   overflow rule (`overflow_near::live_is_room`), as when its session is at or
//!   above `--session-at`. This is the band in which the overflow gate holds
//!   a credit move only because a plan login above the ceiling has room, so
//!   the gate and this move agree (issue #3765). A live login that is itself
//!   room (below `--session-at` and eligible, or above the ceiling with room)
//!   stays, as the gate keeps it;
//! - no eligible, unblocked plan login under the ceiling is room for the
//!   overflow gate (`overflow_near::plan_room`, which the gate reads too):
//!   such a login comes first, even when the hold keeps it out.
//!
//! It then takes the plan login above the ceiling with the most room: one the
//! decision found eligible, with no standing block, that is weekly room for
//! the overflow rule (`overflow_near::above_room`: `fit` rules it out only
//! for the ceiling, both windows below 100%, session room by the margin, and
//! no model week at or above `--week-at`). The move and the hold on credits
//! therefore apply the same test. Off a live login that is not spent, the
//! overflow rule must also have made a per-token move this cycle but for
//! that room (`Verdict::above_held`: a credit login or the API key, every
//! plan login known, and the `--overflow-wait` gate passed), onto a login
//! the organisation pool reaches: one in the live login's organisation, one
//! whose organisation is unknown, or one in another organisation only when
//! the live login may cross. Otherwise the live login keeps its own room, as
//! before. The organisation pool
//! applies as for any move, and the ranking is [`order`] on the room now. A
//! login in another organisation therefore holds the credit move off a live
//! login that has room, as one under the ceiling there does, and is taken
//! once the live login is spent and may cross. The live login is never a
//! candidate. With no such login the verdict is unchanged. The ceiling still applies to every
//! other pass. The swap line of a move onto a login above the ceiling says
//! so (`target_msg::ceiling`).

use super::super::super::decide::target::{self, LiveRoom, fit, order};
use super::super::super::decide::{Decision, Measured, Reading, Reason, relief_reason};
use super::super::super::overflow::near::{above_room, live_is_room, plan_room};
use super::super::super::overflow::{OverflowInput, Verdict, decide_restricted};
use super::super::super::settings::Settings;
use super::super::Snap;
use super::affinity_pool;
use crate::commands::profile::name::ProfileName;
use amplihack_utils::organisation_affinity::Candidate;

/// The verdict with the move onto a login above the ceiling, when the live
/// login is spent or due to move without being room itself, and no login
/// under the ceiling with session room can take the work; `verdict`
/// unchanged otherwise. `eligible` and `may_cross` are
/// the decision's own.
pub(in crate::commands::profile::rotate) fn last_resort(
    snap: &Snap,
    input: &OverflowInput<'_>,
    measured: &[Measured],
    eligible: &[bool],
    may_cross: bool,
    verdict: Verdict,
) -> Verdict {
    let s = input.settings;
    let is_overflow = |n: &ProfileName| input.overflow.iter().any(|e| &e.name == n);
    // Issue #3885: a stay the #3689 rule made off a live login whose named
    // week counts (`Verdict::model_held`) is read as the ALERT off a spent
    // login: that login has no room for the counted model.
    let held = verdict.model_held;
    let spent = held || live_spent(input);
    if (verdict.decision != Decision::Alert && !held) || !(spent || live_moving(input)) {
        return verdict;
    }
    // Off a live login that still has room, only when weekly room above the
    // ceiling alone held a per-token move the wait gate makes this cycle
    // (`Verdict::above_held`) onto a login the organisation pool reaches
    // ([`held_in_pool`]): else the live login keeps its own room.
    if !spent && !(verdict.above_held && held_in_pool(snap, input, may_cross)) {
        return verdict;
    }
    let blocked = |n: &ProfileName| target::standing_block(input.blocks, n, input.now).is_some();
    let plan: Vec<&Measured> = measured
        .iter()
        .zip(eligible)
        .filter(|(c, ok)| **ok && !is_overflow(&c.name) && !blocked(&c.name))
        .filter(|(c, _)| input.live_name != Some(&c.name))
        .map(|(c, _)| c)
        .collect();
    // Any eligible login under the ceiling that is room for the overflow
    // gate (`plan_room`: session room, no model week at `--week-at`), even
    // one the hold keeps out, leaves the decision as the other passes made it.
    if plan.iter().any(|c| plan_room(s, c)) {
        return verdict;
    }
    // The hold's own test (`above_room`), so the login taken is one that
    // holds the credit move, per-model weeks included.
    let above: Vec<(&Measured, u8)> = plan
        .into_iter()
        .filter(|c| above_room(s, c))
        .filter_map(|c| fit(c, 100).ok().map(|room| (c, room)))
        .collect();
    let candidates: Vec<Candidate<'_>> = above
        .iter()
        .map(|(c, _)| Candidate {
            org: snap.org_of(&c.name),
            eligible: true,
            capacity: true,
            room: false,
        })
        .collect();
    let mut pool: Vec<(&Measured, u8)> =
        affinity_pool::pool(snap.source_org(), may_cross, &candidates)
            .into_iter()
            .map(|i| above[i])
            .collect();
    pool.sort_by(|a, b| order(s, *a, *b));
    let Some((to, _)) = pool.first() else {
        return verdict;
    };
    let to = to.name.clone();
    Verdict {
        decision: Decision::Swap {
            to: to.clone(),
            reason: Reason::Threshold,
        },
        tag: None,
        key_held: Vec::new(),
        above_ceiling: Some(to),
        model_declined: None,
        model_held: false,
        ..verdict
    }
}

/// Review round 7: whether a per-token move that weekly room above the
/// ceiling alone held (`Verdict::above_held`) could be made this cycle within
/// the organisation pool. Each overflow login is asked as the pool asks a
/// candidate, offered alone (`decide_restricted`), and the pool then keeps
/// the live login's organisation first and crosses only when `may_cross`.
/// So a credit login the live login may not cross to holds no move onto a
/// login above the ceiling, as it makes no credit move.
fn held_in_pool(snap: &Snap, input: &OverflowInput<'_>, may_cross: bool) -> bool {
    let held: Vec<Candidate<'_>> = input
        .overflow
        .iter()
        .map(|e| {
            let alone = [e.name.clone()];
            let capacity = decide_restricted(input, Some(&alone)).above_held;
            Candidate {
                org: snap.org_of(&e.name),
                eligible: capacity,
                capacity,
                room: false,
            }
        })
        .collect();
    !affinity_pool::pool(snap.source_org(), may_cross, &held).is_empty()
}

/// Whether the live login is a plan login with no room: a standing block on
/// it, a reading with no room now, or a spend limit on a known reading.
fn live_spent(input: &OverflowInput<'_>) -> bool {
    let Some(live) = input.live_name else {
        return false;
    };
    if input.overflow.iter().any(|e| &e.name == live) {
        return false;
    }
    target::standing_block(input.blocks, live, input.now).is_some()
        || target::live_room(&input.live.reading, false) == LiveRoom::NoRoom
        || (input.live.spend_limit && !input.live.unknown)
}

/// Whether the live login is a plan login with a reading that is not room
/// for the overflow rule ([`live_is_room`]): past `--session-at`, or past
/// `--week-at` or above the ceiling without the room that keeps it. Reached
/// only on the ALERT.
/// A failed probe is not read as one: the gate keeps its verdict as made.
fn live_moving(input: &OverflowInput<'_>) -> bool {
    let Some(live) = input.live_name else {
        return false;
    };
    if input.overflow.iter().any(|e| &e.name == live) || input.live.reading == Reading::Failed {
        return false;
    }
    !live_is_room(input.settings, &Measured::new(live.clone(), input.live))
}

/// D15 with issue #3860: `decision` with a `threshold` swap relabelled by
/// `decide::relief_reason`, except a move this pass made onto a login above
/// the ceiling (`above`, the verdict's `above_ceiling`), which stays a due
/// `threshold` swap.
pub(in crate::commands::profile::rotate) fn relief(
    s: &Settings,
    decision: Decision,
    measured: &[Measured],
    above: Option<&ProfileName>,
) -> Decision {
    match &decision {
        Decision::Swap { to, .. } if above == Some(to) => decision,
        _ => relief_reason(s, decision, measured),
    }
}

#[cfg(test)]
#[path = "tests_issue_3860_cycle.rs"]
mod tests_issue_3860_cycle;

#[cfg(test)]
#[path = "tests_issue_3860_band.rs"]
mod tests_issue_3860_band;

#[cfg(test)]
#[path = "tests_issue_3860_round7.rs"]
mod tests_issue_3860_round7;
