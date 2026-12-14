//! Issue #3860: the last-resort move onto a login above `--target-week-max`.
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
//! - the verdict is the ALERT, so no plan move and no move onto a credit
//!   login or the API key was chosen;
//! - no credit login is usable (`Verdict::credit_available` is false): a
//!   credit login the overflow rules defer, for the reset wait or an unknown
//!   plan login, keeps the decision as it is, so a usable credit login always
//!   comes first;
//! - the live login is a plan login, not an overflow login;
//! - the live login has no room as measured: a standing block, a window at
//!   100% (or an exhausted, excluded or ended-owner reading), or a spend
//!   limit on a known reading;
//! - no eligible, unblocked plan login is under the ceiling ([`fit`]).
//!
//! It then takes the plan login above the ceiling with the most room: one the
//! decision found eligible, with no standing block, that `fit` rules out only
//! for the ceiling, below 100% of both windows, and with session room by the
//! margin (rule 1 of issue #1906). The organisation pool applies as for any
//! move, and the ranking is [`order`] on the room now. The live login is
//! never a candidate. With no such login the verdict is unchanged.
//!
//! Order of preference: a login under the ceiling by every existing pass,
//! then a credit login or the API key by the existing overflow rules, then a
//! login above the ceiling. The ceiling still applies to every other pass.
//! The swap line of a move this pass chose says so (`target_msg::ceiling`).

use super::super::super::decide::target::{self, LiveRoom, Unfit, fit, order};
use super::super::super::decide::{Decision, Measured, Reason, session_room};
use super::super::super::overflow::{OverflowInput, Verdict};
use super::super::Snap;
use super::affinity_pool;
use crate::commands::profile::name::ProfileName;
use amplihack_utils::organisation_affinity::Candidate;

/// The verdict with the last-resort move onto a login above the ceiling, when
/// the live login is spent and nothing else is usable; `verdict` unchanged
/// otherwise. `eligible` and `may_cross` are the decision's own.
pub(in crate::commands::profile::rotate) fn last_resort(
    snap: &Snap,
    input: &OverflowInput<'_>,
    measured: &[Measured],
    eligible: &[bool],
    may_cross: bool,
    verdict: Verdict,
) -> Verdict {
    if verdict.decision != Decision::Alert || verdict.credit_available || !live_spent(input) {
        return verdict;
    }
    let s = input.settings;
    let is_overflow = |n: &ProfileName| input.overflow.iter().any(|e| &e.name == n);
    let blocked = |n: &ProfileName| target::standing_block(input.blocks, n, input.now).is_some();
    let plan: Vec<&Measured> = measured
        .iter()
        .zip(eligible)
        .filter(|(c, ok)| **ok && !is_overflow(&c.name) && !blocked(&c.name))
        .filter(|(c, _)| input.live_name != Some(&c.name))
        .map(|(c, _)| c)
        .collect();
    // Any eligible login under the ceiling, even one that rule 1 or the hold
    // keeps out, leaves the decision as the other passes made it.
    if plan.iter().any(|c| fit(c, s.target_week_max).is_ok()) {
        return verdict;
    }
    let above: Vec<(&Measured, u8)> = plan
        .into_iter()
        .filter(|c| fit(c, s.target_week_max) == Err(Unfit::AboveCeiling))
        .filter(|c| session_room::has_session_room(s, c))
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
        ..verdict
    }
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

#[cfg(test)]
#[path = "tests_issue_3860_cycle.rs"]
mod tests_issue_3860_cycle;
