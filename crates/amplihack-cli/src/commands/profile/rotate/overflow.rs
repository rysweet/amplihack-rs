//! The rotator's overflow policy (issue #1606): a pure function of the
//! settings, the readings with their reset times, the overflow entries, the
//! spend blocks and the clock. See `tests_overflow` for the contract and
//! "Rotate overflow" in docs/reference/profile-command.md.
//!
//! - With no overflow profiles the verdict is exactly `decide` (P1).
//! - A plan login has capacity when its probe read `ok` and its session and
//!   week use pass [`Gate::plan_capacity`] (below `--session-at` and
//!   `--week-at`). Only auto-switch applies this test now, read from the
//!   running rotator (`candidate::may_return_to`, `tests_gate_record`). The
//!   rotator's own choice of a plan login is the one target rule (#2910).
//! - Onto overflow only when the live plan login is at a threshold (and its
//!   probe did not fail), no plan login, live included, is room (`target::fit`
//!   and, issue #3538, for a credit tier below `--session-at`: `overflow_near`),
//!   no plan probe is unknown (#1698), no plan profile is skipped as `directory
//!   refused`, and the shared [`Gate`] allows it: the earliest plan reset is
//!   more than `overflow_wait` away (unknown only with `--overflow-unknown-reset
//!   1`). A move `decide` makes onto a login at or above `--session-at` gives
//!   way to a credit tier. Auto-switch decides in this order, with its own room.
//! - Issue #3558: a plan login whose stored reset has passed is unknown, not
//!   capacity within the wait. Its reset is left out of the earliest plan
//!   reset. Before an alert or an above-threshold fallback, the cycle reads
//!   those logins again ([`Verdict::passed`]), regardless of credit availability.
//! - The overflow profile chosen is the first usable one by tier, then by
//!   file order within a tier.
//! - Off overflow as soon as a plan login is room, the first of the one
//!   ranking, ignoring `--hold` and both margins (P2); onto a login at or
//!   above `--session-at` only off the API key or a blocked credit login.
//! - Issue #3728: a credit login is a target only when it takes the work
//!   (`credit::takes`: the per-model week ceiling, and its session below
//!   `--session-at`). A live credit login at a threshold, or projected to
//!   reach `--session-at`, is left for a plan login with more room, else for
//!   the next credit login that takes the work (`credit::trigger`).
//! - A `profile switch` pin (`rotate::pin`, #1691) wins over every rule here:
//!   the cycle stops on it before measuring, so none runs (`tests_pin_overflow`).
//! - A spend-limit reading on the API-key profile blocks it, once per block.
//!   Issue #3627: a credit login's reading never blocks it and never leaves
//!   it out. A full session or week window is not a limit on a credit login,
//!   whose extra usage pays past the plan windows, and the probe's spend
//!   state is a phrase match over the usage page, which does not show a
//!   member's individual spend limit. A credit login is blocked only by a
//!   declined call (`step_block`, `credit_entry`), and a later accepted call
//!   ends the block (`call_check`).
//! - Issue #1700: the API-key profile is the entry at [`PLATFORM_TIER`],
//!   after every credit tier, and the API-key block covers it. Off the API
//!   key, every cycle and ignoring the hold: a plan login that is room, else a
//!   usable credit profile, else any eligible plan login (#3538); blocked with
//!   none, an ALERT that stays (no swap, no loop).
//! - Issue #1804: the API-key entry exists only when `overflow=` marks it,
//!   and every per-token profile waits for plan logins. Off a plan login
//!   the order is `decide`, then the marked per-token profiles by tier, then
//!   the ALERT. Issue #2910: `decide` is the one target rule, so a plan login
//!   below 100% on both windows is a target for a live login with no room.
//! - "No plan login has room" covers measured logins only. A plan login that
//!   was skipped as busy ([`crate::commands::profile::rotate::observe::Snap::unmeasured_plan`])
//!   or failed its probe is unknown, not empty: while one is unknown the
//!   API-key tier is not used and [`Verdict::key_held`] names them for the
//!   ALERT. Credit tiers do not wait for a busy login or a probe that read
//!   a state such as `not_logged_in`: they have a spend limit and a marked
//!   account behind them, and the `per-token` line gives the count. Credit
//!   tiers do wait, off a plan login, for a [`Measured::unknown`] probe (not
//!   one counted full from a stored reading, #3538, `stored_full`) and for a
//!   plan profile skipped as `directory refused` (#1698): that login might
//!   have capacity. An excluded login is the operator's choice: neither.
//! - A key in the `$HOME` files can make the live reading `Failed`
//!   (`key_check` says which), and then the per-token tier is not tried off
//!   a plan login. Nothing is lost: Claude is already using that key, a
//!   swap would not change the billing, and the cycle logs the ALERT.
//!   Without a home key the move fails its login check. `decide`'s swap on
//!   `Failed` is also dropped, after this function, by
//!   `damp::keep_for_home_key`. A normal live reading follows every rule.

use super::decide::{Decision, Measured, Reading, Reason, decide, target};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::overflow::{OverflowEntry, PLATFORM_TIER};

#[path = "overflow_blocked.rs"]
mod blocked_room;
#[path = "overflow_capacity.rs"]
mod capacity;
#[path = "overflow_credit.rs"]
pub(super) mod credit;
#[path = "overflow_near.rs"]
mod near;
#[path = "overflow_verdict.rs"]
mod verdict;
use blocked_room::{active, no_room, unblocked};
#[cfg(test)]
pub use capacity::regains;
pub use capacity::{earliest_plan_reset, gate};
pub use verdict::{Hold, OverflowInput, Tag, Verdict};

#[cfg(test)]
pub fn decide_overflow(i: &OverflowInput<'_>) -> Verdict {
    decide_restricted(i, None)
}

/// The verdict with the plan targets restricted to `permitted` (the
/// organisation pool, `observe::affinity`); `None` for no restriction.
pub fn decide_restricted(i: &OverflowInput<'_>, permitted: Option<&[ProfileName]>) -> Verdict {
    let allowed = |name: &ProfileName| permitted.is_none_or(|names| names.contains(name));
    let s = i.settings;
    let gate = gate(s);
    // Tried by tier; a stable sort keeps the given order within a tier.
    let mut order: Vec<&OverflowEntry> = i.overflow.iter().collect();
    order.sort_by_key(|e| e.tier);
    let platform = order
        .iter()
        .find(|e| e.tier == PLATFORM_TIER)
        .map(|e| &e.name);
    let order: Vec<&ProfileName> = order.into_iter().map(|e| &e.name).collect();
    let is_overflow = |n: &ProfileName| order.contains(&n);
    let live_over = i.live_name.is_some_and(is_overflow);
    let platform_blocked = i.platform_block.is_some_and(|b| i.now < b.until);
    let live_platform = platform.is_some() && i.live_name == platform;

    // Issue #2890: a plan login with an active spend block contributes a
    // reading with no room, whatever its probe said. One substitution on
    // the inputs, made in the two places a plan login is read from: the
    // live login here and the plan candidates in `plan` below. Every rule
    // under those reads the substituted values and is itself unchanged.
    // Overflow profiles keep the block rules they already have (`blocked`
    // below), which is why the substitution asks `!is_overflow`.
    let mut live = i.live.clone();
    if i.live_name
        .is_some_and(|n| !is_overflow(n) && active(i.blocks, n, i.now))
    {
        (live.reading, live.windows) = no_room();
    }

    // The plan candidates, carrying the issue #2890 substitution: the
    // filter has already established that none of these is an overflow
    // profile, so an active block on one is a block on a plan login. The
    // lookups below read `i.candidates` because they search by an overflow
    // name, which this never rewrites.
    let plan: Vec<Measured> = i
        .candidates
        .iter()
        .filter(|c| !is_overflow(&c.name))
        .map(|c| {
            let mut c = c.clone();
            if active(i.blocks, &c.name, i.now) {
                (c.reading, c.windows) = no_room();
                c.unknown = false; // Issue #3494: known to have no room.
            }
            c
        })
        .collect();
    let targets: Vec<Measured> = plan.iter().filter(|c| allowed(&c.name)).cloned().collect();
    let room = near::room(s, &targets); // Issue #3538: below `--session-at`.
    // Issue #3627: a spend-limit reading counts only on the API-key profile.
    // On a credit login it is not a limit: only a declined call is.
    let spent = |c: &ProfileName, spend_limit: bool| spend_limit && Some(c) == platform;
    // Spend-limit evidence on the API-key profile, live or candidate,
    // blocks it once.
    let mut new_blocks = Vec::new();
    if let Some(live) = i.live_name
        && live_over
        && !active(i.blocks, live, i.now)
        && spent(live, i.live.spend_limit)
    {
        new_blocks.push(live.clone());
    }
    for &o in &order {
        if Some(o) == i.live_name || active(i.blocks, o, i.now) {
            continue;
        }
        if i.candidates
            .iter()
            .any(|c| &c.name == o && spent(o, c.spend_limit))
        {
            new_blocks.push(o.clone());
        }
    }
    let blocked = |n: &ProfileName| {
        active(i.blocks, n, i.now)
            || new_blocks.contains(n)
            || (platform_blocked && Some(n) == platform)
    };
    // The first overflow profile by tier, then given order, that may be
    // moved to: a candidate, not live, not blocked, its probe did not fail.
    // Issue #3627: a credit login whose usage page matched a spend-limit
    // phrase reads as failed, but the phrase is not a limit on it; the entry
    // call decides. `credit_only` leaves the API-key profile out. Issue
    // #3728: only a credit login that `credit::takes` the work, and with
    // `below` only one whose session is below `--session-at`.
    let next_where = |credit_only: bool, below: bool| {
        order
            .iter()
            .copied()
            .filter(|o| !(credit_only && Some(*o) == platform))
            .filter(|o| Some(*o) != i.live_name && !blocked(o))
            .filter(|o| allowed(o))
            .find_map(|o| {
                i.candidates.iter().find(|c| {
                    let read =
                        c.reading != Reading::Failed || (c.spend_limit && Some(o) != platform);
                    let room = credit::takes(s, c) && (!below || credit::below(s, c));
                    &c.name == o && read && !spent(o, c.spend_limit) && room
                })
            })
            .map(|c| c.name.clone())
    };
    let next_in = |credit_only: bool| next_where(credit_only, false);
    let trigger = credit::trigger(s, i.live, i.live_projected);
    let live_spent = live_over && (i.live_name.is_some_and(blocked) || trigger.is_some());
    // Issue #2910 (F7): a probe that said nothing is unknown even when its
    // last good reading stands in for it. Issue #3494: a plan login with an
    // active block is never unknown, whatever its probe or skip returned.
    let declined: Vec<ProfileName> = unblocked(i.refused, i.blocks, i.now)
        .filter(|n| !is_overflow(n))
        .cloned()
        .collect();
    let passed = capacity::passed(s, &plan, i.now);
    let unknown_plan: Vec<ProfileName> = unblocked(i.unmeasured_plan, i.blocks, i.now)
        .cloned()
        .chain(
            plan.iter()
                .filter(|c| c.reading == Reading::Failed || c.unknown)
                .map(|c| c.name.clone()),
        )
        .chain(declined.iter().cloned())
        .chain(passed.iter().cloned()) // Issue #3558: no reading of its room now.
        .collect();
    // The plan logins that hold a usable marked overflow profile back.
    let overflow_held = if live_over || next_in(false).is_none() {
        Vec::new()
    } else {
        capacity::holders(s, &plan, &unknown_plan, i.now, next_in(true).is_none())
    };
    let verdict = |decision, tag, next_plan_reset| Verdict {
        decision,
        tag,
        new_blocks: new_blocks.clone(),
        next_plan_reset,
        unknown_plan: unknown_plan.clone(),
        passed: Vec::new(),
        key_held: Vec::new(),
        overflow_held: overflow_held.clone(),
        credit_available: next_in(true).is_some(),
        model_declined: None,
        model_way: None,
        live_spent,
    };
    // Read passed resets before an alert or fallback, even without usable
    // credit. Only a fresh reading establishes whether capacity has returned.
    let reread = |v: Verdict| Verdict {
        passed: passed.clone(),
        ..v
    };
    // The next per-token profile; the API key only with every plan login known
    // and, issue #3538, none `near` (eligible, at or above `--session-at`).
    let next_paid = |near: bool| next_in(near || !unknown_plan.is_empty());
    // No per-token move: `d`, naming the unknown logins if only they stopped it.
    let no_move = |d, earliest: Option<i64>| {
        let held = gate.far(earliest, i.now) && next_in(true).is_none() && next_in(false).is_some();
        Verdict {
            key_held: if held {
                unknown_plan.clone()
            } else {
                Vec::new()
            },
            ..verdict(d, None, None)
        }
    };
    let swap = |to: ProfileName, reason| Decision::Swap { to, reason };

    if !live_over {
        let d = decide(s, &live.reading, &targets, i.swapped_at, i.now);
        // Everything below replaces only the ALERT off a live login at a
        // threshold, or a move onto a login at or above `--session-at`
        // (#3538), and never for a live login whose state is unknown.
        let onto_near = near::onto_near(s, &d, &targets);
        if live.reading == Reading::Failed {
            // Recover expired candidate readings before an alert or near
            // fallback. The caller still damps any failed-probe swap.
            let needed = d == Decision::Alert || onto_near;
            let v = verdict(d, None, None);
            return if needed { reread(v) } else { v };
        }
        // Issue #3689: a spent model week alone never enters overflow.
        if let Some((kept, model)) = near::model_only(s, &live, &targets, &d, onto_near) {
            let model_declined = model.filter(|_| next_in(false).is_some());
            return Verdict {
                model_declined,
                ..verdict(kept, None, None)
            };
        }
        if d != Decision::Alert && !onto_near {
            return verdict(d, None, None);
        }
        // Per-token profiles only when no plan login, live included, is room
        // (`overflow_near`); otherwise `d` stands. The API key also needs
        // every one measured and none eligible at or above `--session-at`.
        let name = i.live_name.cloned();
        let name = name.unwrap_or_else(|| ProfileName::parse("live").expect("a valid name"));
        let rooms = near::rooms(s, &Measured::new(name, &live), &plan);
        if rooms.below_at {
            return verdict(d, None, None);
        }
        // Issue #3689: session and all-models room comes before overflow.
        let paid = order.iter().any(|o| Some(*o) != i.live_name && !blocked(o));
        if let Some((d, way)) = near::model_way(s, &targets, &d).filter(|_| paid) {
            let model_way = Some(way);
            return Verdict {
                model_way,
                ..verdict(d, None, None)
            };
        }
        // An unknown plan probe (timed out, or `claude` could not run) or a
        // plan profile skipped as `directory refused` might have capacity,
        // so it holds every per-token move (issue #1698). A login that read
        // `not_logged_in`, `unparsed`, `spend_limit`, or `ok` with no week
        // figure does not. Issue #3558: nor is a login whose stored reset has
        // passed known, the live one included; the cycle reads the others again.
        let held = plan.iter().any(|c| c.unknown)
            || !declined.is_empty()
            || !passed.is_empty()
            || capacity::reset_passed(s, &live.reading, &live.windows, i.now);
        let pool = std::iter::once((&live.reading, &live.windows))
            .chain(plan.iter().map(|c| (&c.reading, &c.windows)));
        let earliest = earliest_plan_reset(s, pool, i.now);
        if !held
            && gate.far(earliest, i.now)
            && let Some(to) = next_paid(rooms.near)
        {
            return verdict(swap(to, Reason::OverflowIn), Some(Tag::In), earliest);
        }
        if rooms.near {
            return reread(verdict(d, None, None)); // It holds the API key.
        }
        return reread(no_move(d, earliest));
    }

    // On overflow: leave for the best plan login that is room (issue #2910:
    // the one ranking; #3538: below `--session-at`). It costs nothing.
    if let Some((to, _)) = target::ranked(s, &room, 0).first() {
        let to = (*to).clone();
        return verdict(swap(to, Reason::OverflowOut), Some(Tag::Out), None);
    }
    // Past here no plan login is room, so every branch below has only the
    // per-token profiles, a stay or the ALERT; or, off the API key or a
    // profile that cannot spend, a login at or above `--session-at` (`last`).
    let out = |o| verdict(o, Some(Tag::Out), None);
    let near_out = near::last_way_off(s, &targets);
    let last = |d| near_out.clone().map_or(d, out);
    let earliest = earliest_plan_reset(s, plan.iter().map(|c| (&c.reading, &c.windows)), i.now);
    if live_platform {
        // On the API key: credits cost less, so a usable credit profile is a
        // way off, at once, and else `last`. Blocked, with nowhere to go, an
        // ALERT that stays: no swap is attempted.
        if let Some(to) = next_in(true) {
            return verdict(swap(to, Reason::OverflowOut), Some(Tag::Out), None);
        }
        if platform_blocked {
            return reread(last(verdict(Decision::Alert, Some(Tag::On), None)));
        }
        return reread(last(verdict(Decision::Stay, Some(Tag::On), earliest)));
    }
    if i.live_name.is_some_and(blocked) {
        // The live overflow cannot spend and no plan login is room: the next
        // per-token tier if the wait holds, else `last`, else (#3568) the
        // plan login that regains first.
        if gate.far(earliest, i.now)
            && let Some(to) = next_paid(near_out.is_some())
        {
            return reread(verdict(
                swap(to, Reason::OverflowIn),
                Some(Tag::In),
                earliest,
            ));
        }
        let off = near::way_off_blocked(s, &targets);
        return reread(off.map_or_else(|| no_move(Decision::Alert, earliest), out));
    }
    // A failed live probe: the failed-probe rules with plan candidates as
    // the only targets (`damp` then applies).
    if i.live.reading == Reading::Failed
        && let d @ Decision::Swap { .. } = decide(s, &i.live.reading, &targets, i.swapped_at, i.now)
    {
        return verdict(d, Some(Tag::Out), None);
    }
    // Issue #3728: a live credit login at a threshold, or projected to reach
    // `--session-at`, is left for the best plan login with more room than it
    // has, else for the next credit login below `--session-at` (`credit`).
    if trigger.is_some() {
        let ways = credit::plan_ways(s, &targets);
        if let Some((to, _)) = target::ranked(s, &ways, credit::floor(s, i.live)).first() {
            return reread(out(swap((*to).clone(), Reason::OverflowOut)));
        }
        if let Some(to) = next_where(true, true) {
            let v = verdict(swap(to, Reason::OverflowIn), Some(Tag::In), earliest);
            return reread(v);
        }
    }
    // Otherwise stay on overflow. Issue #3728: a stated plan reset that has
    // passed is read again first, as before a fallback (#3558).
    reread(verdict(Decision::Stay, Some(Tag::On), earliest))
}
