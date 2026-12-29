//! The rotator's overflow policy (issue #1606): a pure function of the
//! settings, the readings with their reset times, the overflow entries, the
//! logins with no room this cycle and the clock. See `tests_overflow` for the contract and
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
//!   #3860: weekly room above the ceiling holds every tier (`overflow_above`).
//! - Issue #3558: a plan login whose stored reset has passed is unknown, not
//!   capacity within the wait. Its reset is left out of the earliest plan
//!   reset. Before an alert or an above-threshold fallback, the cycle reads
//!   those logins again ([`Verdict::passed`]), regardless of credit availability.
//! - The overflow profile chosen is the first usable one by tier, then by
//!   file order within a tier.
//! - Off overflow as soon as a plan login is room, the first of the one
//!   ranking, ignoring `--hold` (P2); #1906: onto a plan login with session
//!   room (`session_room::with_room`), except off a login that cannot serve.
//! - Issue #3728: credit targets, and a live credit login each cycle, are
//!   judged by the plan logins' lines; see [`credit`].
//! - A `profile switch` pin (`rotate::pin`, #1691) wins over every rule here:
//!   the cycle stops on it before measuring, so none runs (`tests_pin_overflow`).
//! - A spend-limit reading on the API-key profile leaves it out for the
//!   cycle that read it, with one line. Issue #3627: a credit login's reading
//!   never leaves it out, and #3778: nor does a failed probe. A full session or week window
//!   is not a limit on a credit login, whose extra usage pays past the plan
//!   windows, and the probe's spend state is a phrase match over the usage
//!   page, which does not show a member's spend limit. A credit login is
//!   left out only for a cycle: one with a limit event on it (issue #3997)
//!   or a call on it not accepted (`credit_entry`).
//! - Issue #1700: the API-key profile is the entry at [`PLATFORM_TIER`],
//!   after every credit tier, and an event on it leaves it out. Off the API
//!   key, every cycle and ignoring the hold: a plan login that is room, else a
//!   usable credit profile, else a plan login (#3538, #3758: `serve_way`);
//!   with no room and none, an ALERT that stays (no swap, no loop).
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

use super::decide::{Decision, Measured, Reading, Reason, session_room};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::overflow::{OverflowEntry, PLATFORM_TIER};

#[path = "overflow_capacity.rs"]
mod capacity;
#[path = "overflow_credit.rs"]
pub(super) mod credit;
#[path = "overflow_near.rs"]
pub(in crate::commands::profile::rotate) mod near;
#[path = "overflow_no_room.rs"]
mod no_room_set;
#[path = "overflow_verdict.rs"]
mod verdict;
pub use capacity::{earliest_plan_reset, gate, regains, reset_passed};
use no_room_set::{key_spent, key_spent_now, known, no_room};
pub use verdict::{Fallback, Hold, OverflowInput, ServeWay, Tag, Unserving, Verdict};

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
    let live_platform = platform.is_some() && i.live_name == platform;

    // Issue #2890: a plan login with no room this cycle reads no room,
    // whatever its probe said: one substitution, on the live login here and
    // the plan candidates in `plan` below. Overflow profiles keep their own
    // rules (`no_room_now` below), hence `!is_overflow`.
    let kept_out = |n: &ProfileName| i.no_room.contains(n);
    let mut live = i.live.clone();
    if i.live_name.is_some_and(|n| !is_overflow(n) && kept_out(n)) {
        (live.reading, live.windows) = no_room();
    }

    // The plan candidates, with the issue #2890 substitution. The lookups
    // below read `i.candidates`: they search by an overflow name.
    let plan: Vec<Measured> = i
        .candidates
        .iter()
        .filter(|c| !is_overflow(&c.name))
        .map(|c| {
            let mut c = c.clone();
            if kept_out(&c.name) {
                (c.reading, c.windows) = no_room();
                c.unknown = false; // Issue #3494: known to have no room.
            }
            c
        })
        .collect();
    // Issue #3885: when every spent model week of a plan login is named, it
    // regains room on its session and all-models week, so a named model's
    // reset neither starts nor ends a wait, and hides no passed reset.
    let plan_apart: Vec<Measured> = plan.iter().map(|c| near::named_apart(s, c)).collect();
    // Issue #3736: the plan-room guard (`near::guard`), and what it held back.
    let not_run = live_over || i.live_name.is_some_and(kept_out);
    let (mut targets, mut session_line) = near::guard(s, i.live, not_run, &plan);
    targets.retain(|c| allowed(&c.name));
    session_line.retain(|n| allowed(n));
    let spent = |c: &ProfileName, spend_limit: bool| key_spent(c, spend_limit, platform);
    // Spend-limit evidence on the API-key profile, live or candidate, leaves
    // it out this cycle (issue #3997: read again each cycle, never stored).
    let key_spent_now = key_spent_now(i, &order, platform, live_over);
    let no_room_now = |n: &ProfileName| kept_out(n) || key_spent_now.contains(n);
    let platform_out = platform.is_some_and(no_room_now);
    // The first overflow profile by tier, then given order, that may be
    // moved to: a candidate, not live, with room this cycle. Issues #3627 and #3778:
    // no reading of a credit login, a failed probe included, leaves it out;
    // the entry call decides. Only the API key's failed probe does. `credit_only`
    // leaves the API key out. Issue #3728: only a credit login that `credit::takes`
    // the work, and with `below` only one whose session is below `--session-at`.
    let next_where = |credit_only: bool, below: bool| {
        order
            .iter()
            .copied()
            .filter(|o| !(credit_only && Some(*o) == platform))
            .filter(|o| Some(*o) != i.live_name && !no_room_now(o))
            .filter(|o| allowed(o))
            .find_map(|o| {
                i.candidates.iter().find(|c| {
                    let read = c.reading != Reading::Failed || Some(o) != platform;
                    let room = credit::takes(s, c) && (!below || credit::below(s, c));
                    &c.name == o && read && !spent(o, c.spend_limit) && room
                })
            })
            .map(|c| c.name.clone())
    };
    let next_in = |credit_only: bool| next_where(credit_only, false);
    // Issue #3728, point 12: a credit target is judged by a plan target's
    // session line. One below `--session-at` first; one at or above it only
    // when no plan login is eligible (`near`); the API key, which states no
    // session, after every credit login, as before (#1700).
    let next_by_line = |credit_only: bool, near: bool| {
        let at_or_above = || next_where(true, false).filter(|_| !near);
        let key = || next_where(credit_only, true);
        next_where(true, true).or_else(at_or_above).or_else(key)
    };
    let trigger = credit::trigger(s, i.live, i.live_projected);
    let live_spent = live_over && i.live_name.is_some_and(no_room_now);
    let move_due = live_over && trigger.is_some();
    // Issue #2910 (F7): a probe that said nothing is unknown even when its
    // last good reading stands in for it. Issue #3494: a plan login with no
    // room this cycle is never unknown, whatever its probe or skip returned.
    let declined: Vec<ProfileName> = known(i.refused, i.no_room)
        .filter(|n| !is_overflow(n))
        .cloned()
        .collect();
    let passed = capacity::passed(s, (&plan, &plan_apart), i.now);
    let unknown_plan: Vec<ProfileName> = known(i.unmeasured_plan, i.no_room)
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
        let read = (&plan[..], &plan_apart[..]);
        capacity::holders(s, read, &unknown_plan, i.now, next_in(true).is_none())
    };
    let verdict = |decision, tag, next_plan_reset| Verdict {
        decision,
        tag,
        key_spent: key_spent_now.clone(),
        next_plan_reset,
        unknown_plan: unknown_plan.clone(),
        passed: Vec::new(),
        key_held: Vec::new(),
        overflow_held: overflow_held.clone(),
        credit_available: next_in(true).is_some(),
        model_declined: None,
        model_way: None,
        live_spent,
        move_due,
        session_line: session_line.clone(),
        serve_way: None,
        above_ceiling: None,
        above_held: false,
        live_kept: false,
        model_held: false,
    };
    // Read passed resets before an alert or fallback, even without usable
    // credit. Only a fresh reading establishes whether capacity has returned.
    let reread = |v: Verdict| Verdict {
        passed: passed.clone(),
        ..v
    };
    // The next per-token profile; the API key only with every plan login known
    // and, issue #3538, none `near` (eligible, at or above `--session-at`).
    let next_paid = |near: bool| next_by_line(near || !unknown_plan.is_empty(), near);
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
        let d = session_room::decide(s, &live, not_run, &targets, i.swapped_at, i.now);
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
            // Issue #3885: a counted stay may still take plan capacity above
            // the ceiling (`Verdict::model_held`).
            let model_held = i.live_counted && kept == Decision::Stay && d != Decision::Stay;
            return Verdict {
                model_declined,
                model_held,
                ..verdict(kept, None, None)
            };
        }
        if d != Decision::Alert && !onto_near {
            return verdict(d, None, None);
        }
        // Per-token profiles only when no plan login, live included, is room
        // (`overflow_near`); else `d` stands. The API key also needs every one
        // measured and none eligible at or above `--session-at` (`plan`, #3736).
        let name = i.live_name.cloned();
        let name = name.unwrap_or_else(|| ProfileName::parse("live").expect("a valid name"));
        let live_m = Measured::new(name, &live);
        let rooms = near::rooms(s, &live_m, &plan);
        if rooms.below_at {
            return verdict(d, None, None);
        }
        // Issue #3689: session and all-models room comes before overflow.
        let tiers = order
            .iter()
            .any(|o| Some(*o) != i.live_name && !no_room_now(o));
        if tiers && let Some((d, way)) = near::model_way(s, (&live, not_run), &targets, &d) {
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
        // Issue #3885: the live login regains room as `plan_apart` does.
        let apart = near::named_apart(s, &live_m);
        let unknown = plan.iter().any(|c| c.unknown)
            || !declined.is_empty()
            || !passed.is_empty()
            || capacity::reset_passed(s, &apart.reading, &apart.windows, i.now);
        let pool = std::iter::once(&apart)
            .chain(&plan_apart)
            .map(|c| (&c.reading, &c.windows));
        let earliest = earliest_plan_reset(s, pool, i.now);
        let paid = next_paid(rooms.near).filter(|_| !unknown && gate.far(earliest, i.now));
        if let Some(to) = paid.clone().filter(|_| !rooms.above) {
            return verdict(swap(to, Reason::OverflowIn), Some(Tag::In), earliest);
        }
        if rooms.near || rooms.above {
            // The API key; #3860: every tier, `above_held` if the gate moves.
            let kept = near::keep_live(rooms, d.clone(), tiers); // The live login's own room.
            let v = verdict(kept.clone(), None, None).held_above(rooms.above && paid.is_some());
            return reread(v.kept_live(kept != d));
        }
        return reread(no_move(d, earliest));
    }

    // On overflow: leave for the best plan login that is room (#2910: the
    // one ranking; #3538: below `--session-at`; #1906 rule 1: session room;
    // #3860: then one above the ceiling, `near::way_off`). It costs nothing.
    let ways = session_room::with_room(s, &targets);
    if let Some((d, above)) = near::way_off(s, &near::room(s, &ways), &plan, i.now) {
        return verdict(d, Some(Tag::Out), None).above(above);
    }
    // Past here no plan login is room. #3758: off a login that cannot serve,
    // `near::serve_way`; its tier hold (`held`) reads all `targets`, so a plan
    // login below 100% beats a credit login at `--session-at` (3758 (g), (h)).
    let out = |o| verdict(o, Some(Tag::Out), None);
    let near_out = near::last_way_off(s, &ways, i.now);
    let last = |d| near_out.clone().map_or(d, out);
    let held = near::last_way_off(s, &targets, i.now).is_some(); // `near_out` implies it.
    let serve = |live| near::serve_way(s, (&ways, &targets), (live, i.regains_first), i.now);
    let off = |(d, way)| out(d).serving(way);
    let pool = plan_apart.iter().map(|c| (&c.reading, &c.windows));
    let earliest = earliest_plan_reset(s, pool, i.now);
    if live_platform {
        // On the API key: a cheaper credit login, else `last`; with no room, `serve_way`, else ALERT.
        if let Some(to) = next_by_line(true, (platform_out && held) || near_out.is_some()) {
            return verdict(swap(to, Reason::OverflowOut), Some(Tag::Out), None);
        }
        if platform_out {
            let alert = || verdict(Decision::Alert, Some(Tag::On), None);
            return reread(serve(Unserving::KeySpent).map_or_else(alert, off));
        }
        return reread(last(verdict(Decision::Stay, Some(Tag::On), earliest)));
    }
    if i.live_name.is_some_and(no_room_now) {
        // The live overflow cannot spend and no plan login is room: the next
        // tier if the wait holds, else `serve_way` (#3568, #3758).
        if gate.far(earliest, i.now)
            && let Some(to) = next_paid(held)
        {
            let v = verdict(swap(to, Reason::OverflowIn), Some(Tag::In), earliest);
            return reread(v);
        }
        let way = serve(Unserving::CreditCannotSpend);
        return reread(way.map_or_else(|| no_move(Decision::Alert, earliest), off));
    }
    // A failed live probe: the failed-probe rules, `damp`, #1906 rule 1.
    if i.live.reading == Reading::Failed
        && let d @ Decision::Swap { .. } =
            session_room::decide(s, i.live, true, &targets, i.swapped_at, i.now)
    {
        return verdict(d, Some(Tag::Out), None);
    }
    // Issue #3728: a live credit login at a threshold, or projected to reach
    // `--session-at`, is left only for a credit login below the line (#3736).
    if trigger.is_some()
        && let Some(to) = next_where(true, true)
    {
        let v = verdict(swap(to, Reason::OverflowIn), Some(Tag::In), earliest);
        return reread(v);
    }
    // Otherwise stay. #3728: a passed plan reset is read again first (#3558).
    reread(verdict(Decision::Stay, Some(Tag::On), earliest))
}
