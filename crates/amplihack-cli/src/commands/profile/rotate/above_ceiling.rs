//! Issue #3860: the move off a live plan login onto a plan login above
//! `--target-week-max`.
//!
//! The maintainer's order, first to last: a plan login under the ceiling
//! with session room; a plan login above the ceiling with session room and
//! both windows below 100%, by the target ranking; a credit login or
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
//! measured one still has room.
//!
//! The named credit fallback can start spending credits between readings.
//! Above the ceiling it comes after all other reachable plan targets
//! ([`defer_fallback`]). When live at or above the ceiling with plan room,
//! it yields to another plan login with room on either side of the ceiling.
//! At equality, avoid moving onto it from a login it would yield back to.
//!
//! The fallback hook judges the live login on its measured figures, as this
//! pass does, so a forecast alone never spends credits. A forecast may move
//! the work only onto fallback plan room that the plan rules of the cycle
//! would take, and that would keep it ([`fallback_keeps`]).
//!
//! When the measured move is due and the live login has no room or cannot
//! last, try plan room before the fallback hook, above the ceiling too and
//! without a marked tier. A forecast alone cannot rule out these targets.
//! The gate still checks the chosen reading.
//!
//! Otherwise this pass changes a verdict only when all of these hold:
//!
//! - the verdict is the ALERT: no other pass, credits included, made a move;
//!   or, issue #3885, a stay the #3689 rule made off a live login whose
//!   named model week counts (`Verdict::model_held`), read as off a spent
//!   login, since it has no room for that model;
//! - the live login is a plan login, not an overflow login;
//! - the live login is due to move and does not hold the per-token tiers on
//!   its own account: it has no room as measured (a limit event this cycle, a window
//!   at 100%, or an exhausted, excluded or ended-owner reading, or a spend
//!   limit on a known reading), or it has a reading and is not room for the
//!   overflow rule (`overflow_near::live_is_room`), as when its session is at or
//!   above `--session-at`. This is the band in which the overflow gate holds
//!   a credit move only because a plan login above the ceiling has room, so
//!   the gate and this move agree (issue #3765). A live login that is itself
//!   room (below `--session-at` and eligible, or above the ceiling with room)
//!   stays, as the gate keeps it;
//! - no eligible plan login with room this cycle under the ceiling is room for the
//!   overflow gate (`overflow_near::plan_room`, which the gate reads too):
//!   such a login comes first, even when the hold keeps it out.
//!
//! It then takes the first-ranked plan login above the ceiling: one the
//! decision found eligible, with room this cycle, that is weekly room for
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
//! applies as for any move, and the ranking is [`order`]. A
//! login in another organisation therefore holds the credit move off a live
//! login that has room, as one under the ceiling there does, and is taken
//! once the live login is spent and may cross. The live login is never a
//! candidate. With no such login the verdict is unchanged. The ceiling still applies to every
//! other pass. The swap line of a move onto a login above the ceiling says
//! so (`target_msg::ceiling`).

use super::super::super::decide::target::{self, LiveRoom, fit, order};
use super::super::super::decide::{Decision, Measured, Reading, Reason, needs_swap, relief_reason};
use super::super::super::overflow::near::{above_room, live_is_room, plan_room};
use super::super::super::overflow::{OverflowInput, Verdict, decide_restricted};
use super::super::super::settings::Settings;
use super::super::super::target_lifetime;
use super::super::Snap;
use super::affinity_pool;
use crate::commands::profile::name::ProfileName;
use amplihack_utils::organisation_affinity::{Candidate, preference_permitted};

/// The named fallback can spend even when there is no marked overflow
/// tier, so plan room is tried before it. Only for a move already due on
/// the measured reading or a limit event, off a live login with no room
/// (`room`, where a login that cannot last counts as none), never on the
/// outlook alone.
pub(in crate::commands::profile::rotate) fn before_fallback(
    input: &OverflowInput<'_>,
    room: LiveRoom,
) -> bool {
    let s = input.settings;
    room == LiveRoom::NoRoom
        && s.credit_fallback.name().is_some()
        && input.live_name.is_some_and(|n| {
            (input.no_room.contains(n) || needs_swap(s, &input.live.reading))
                && !input
                    .overflow
                    .iter()
                    .any(|e| &e.name == n || s.credit_fallback.is(&e.name))
        })
}

/// Both above-ceiling choices use the same plan exclusions.
fn available_plan(input: &OverflowInput<'_>, name: &ProfileName) -> bool {
    !input.no_room.contains(name) && !input.overflow.iter().any(|e| &e.name == name)
}

fn plan_target(input: &OverflowInput<'_>, c: &Measured) -> bool {
    input.live_name != Some(&c.name) && available_plan(input, &c.name)
}

/// At the inclusive ceiling, keep a plan login the fallback would
/// immediately yield back to. Above it, also prefer any other reachable
/// plan target before applying organisation preference.
pub(super) fn defer_fallback(
    snap: &Snap,
    input: &OverflowInput<'_>,
    eligible: &[bool],
    may_cross: bool,
) -> Option<usize> {
    let s = input.settings;
    let name = s.credit_fallback.name()?;
    let mut candidates = input.candidates.iter().zip(eligible);
    let i = candidates.clone().position(|(c, ok)| {
        *ok && c.name.as_str() == name
            && plan_target(input, c)
            && matches!(c.reading, Reading::Measured { week, .. }
                if week >= f64::from(s.target_week_max))
    })?;
    let fallback = &input.candidates[i];
    if yields_back(snap, input, fallback) {
        return Some(i);
    }
    if !above_room(s, fallback) {
        return None;
    }
    let other = candidates.any(|(c, ok)| {
        *ok && c.name.as_str() != name
            && plan_target(input, c)
            && above_room(s, c)
            && (may_cross || preference_permitted(snap.source_org(), snap.org_of(&c.name)))
    });
    other.then_some(i)
}

/// Whether `fallback`, once live, would hand the work straight back to the
/// live login on the same readings: it is at or above the ceiling, and the
/// live login has plan room it may leave for.
fn yields_back(snap: &Snap, input: &OverflowInput<'_>, fallback: &Measured) -> bool {
    let s = input.settings;
    let at_ceiling = matches!(fallback.reading, Reading::Measured { week, .. }
        if week >= f64::from(s.target_week_max));
    let Some(live) = input.live_name.filter(|n| available_plan(input, n)) else {
        return false;
    };
    let source = Measured::new(live.clone(), input.live);
    at_ceiling
        && (target::week_reached(s, &fallback.reading)
            || preference_permitted(snap.org_of(&fallback.name), snap.source_org()))
        && (plan_room(s, &source) || above_room(s, &source))
}

/// Whether the named fallback has plan room that would keep the work: the
/// only move onto it that a forecast alone may make. It is a plan target the
/// decision found `eligible`, apart from its rank: no limit event names it,
/// it can last to the next move, it has room and it would not hand the work
/// straight back.
pub(in crate::commands::profile::rotate) fn fallback_keeps(
    snap: &Snap,
    input: &OverflowInput<'_>,
    eligible: &[bool],
) -> bool {
    let s = input.settings;
    input.candidates.iter().zip(eligible).any(|(c, ok)| {
        *ok && s.credit_fallback.is(&c.name)
            && plan_target(input, c)
            && (plan_room(s, c) || above_room(s, c))
            && !yields_back(snap, input, c)
    })
}

/// A live fallback on plan room yields at the ceiling itself, even when
/// the ordinary weekly threshold is higher. A full window or limit event
/// remains the ordinary spent-login case.
fn live_fallback(input: &OverflowInput<'_>) -> bool {
    let s = input.settings;
    input
        .live_name
        .is_some_and(|n| s.credit_fallback.is(n) && !input.overflow.iter().any(|e| &e.name == n))
        && matches!(input.live.reading, Reading::Measured { week, .. }
        if week >= f64::from(s.target_week_max))
}

/// Complete a decision that made no move. A live fallback at the ceiling
/// can also leave for a plan target within it below the usual relief floor.
pub(in crate::commands::profile::rotate) fn last_resort(
    snap: &Snap,
    input: &OverflowInput<'_>,
    eligible: &[bool],
    may_cross: bool,
    before_fallback: bool,
    verdict: Verdict,
) -> Verdict {
    let s = input.settings;
    // Issue #3885: a stay the #3689 rule made off a live login whose named
    // week counts (`Verdict::model_held`) is read as the ALERT off a spent
    // login: that login has no room for the counted model.
    let held = verdict.model_held;
    let spent = held || live_spent(input);
    let leaving_fallback = !spent && live_fallback(input);
    if matches!(verdict.decision, Decision::Swap { .. }) {
        return verdict;
    }
    if !leaving_fallback {
        if verdict.decision != Decision::Alert && !held {
            return verdict;
        }
        // The named fallback can spend independently of the marked tiers.
        // A due login that cannot last must try plan room before either.
        if !spent
            && !before_fallback
            && !(live_moving(input) && verdict.above_held && held_in_pool(snap, input, may_cross))
        {
            return verdict;
        }
    }
    let plan = input
        .candidates
        .iter()
        .zip(eligible)
        .filter(|(c, ok)| **ok && plan_target(input, c))
        .map(|(c, _)| c);
    // The live fallback needs no headroom advantage. Give reachable
    // targets within the ceiling first choice, even below the relief floor.
    // For other sources, any plan room there still blocks this pass.
    let under = plan.clone().any(|c| {
        plan_room(s, c)
            && (!leaving_fallback
                || may_cross
                || preference_permitted(snap.source_org(), snap.org_of(&c.name)))
    });
    if under && !leaving_fallback {
        return verdict;
    }
    let room = if under { plan_room } else { above_room };
    let targets: Vec<_> = plan.filter(|c| room(s, c)).collect();
    let candidates: Vec<Candidate<'_>> = targets
        .iter()
        .map(|c| Candidate {
            org: snap.org_of(&c.name),
            eligible: true,
            capacity: true,
            room: false,
        })
        .collect();
    let pool = affinity_pool::pool(snap.source_org(), may_cross, &candidates);
    let to = if under {
        let pool: Vec<_> = pool.into_iter().map(|i| targets[i].clone()).collect();
        target_lifetime::ranked(snap, s, &pool, 0, input.now)
            .first()
            .map(|(n, _)| (*n).clone())
    } else {
        pool.into_iter()
            .map(|i| targets[i])
            .filter_map(|c| fit(c, 100).ok().map(|room| (c, room)))
            .min_by(|a, b| order(s, *a, *b, input.now))
            .map(|(c, _)| c.name.clone())
    };
    let Some(to) = to else {
        return verdict;
    };
    Verdict {
        decision: Decision::Swap {
            to: to.clone(),
            reason: Reason::Threshold,
        },
        tag: None,
        key_held: Vec::new(),
        above_ceiling: (!under).then_some(to),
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

/// Whether the live login is a plan login with no room: a limit event on it
/// this cycle, a reading with no room now, or a spend limit on a known reading.
fn live_spent(input: &OverflowInput<'_>) -> bool {
    let Some(live) = input.live_name else {
        return false;
    };
    if input.overflow.iter().any(|e| &e.name == live) {
        return false;
    }
    input.no_room.contains(live)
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
