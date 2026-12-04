//! Issue #3627, items 5 and 6 and the owner's rule of 3 December: a step
//! whose attempt started on a credit login and met that login's spend limit
//! waits for the login to stop being live, and for nothing else. A usage
//! reading that shows room does not end the wait, and neither does the date
//! in the message: the wait has no deadline. A plan login's spend limit is
//! unchanged and keeps its capacity wait, which a reading of room ends.
//!
//! The stub `claude` and the step on `$HOME/.claude` are those of the #2857
//! tests. Call 1 runs on X and prints an individual spend limit whose weekly
//! window resets two days ahead. X is a credit login when `overflow=` marks
//! it. Nothing reads or writes a real login or a real rotator, and everything
//! runs on the fixture's virtual clock.

#![cfg(unix)]

use crate::issue_1618_fixture::{Fixture, claude_stdout, describe, events};
use crate::issue_1618_wait_profiles::with_profiles;
use crate::issue_1801_capacity_wait::{
    ROTATOR_ENDINGS, real_clock, rotator_running, run_with_a_swap_without_room_during_wait,
};
use crate::issue_2857_limit_after_a_wait::{home_step, room_on_login};

/// An individual spend limit whose weekly window resets two days after the
/// fixture's clock (2026-10-18 08:00 -07:00).
const SPEND_TWO_DAYS: &str = "You've hit your individual spend limit · run /usage-credits to ask your admin for a higher limit · your weekly limit resets Oct 20, 2pm (America/Los_Angeles)";
/// A credit login's spend-limit wait: no deadline, and no reset read from
/// the message.
const SPEND_WAITING: &str = "waiting_for_capacity reason=spend_limit harness=claude until=none";
const SPEND_START: &str = "start reason=spend_limit wait=login_change harness=claude \
                           reset=none until=none bound=none";

/// Marks X as a credit login: an entry of the `overflow=` order.
fn x_is_a_credit_login(f: &Fixture) {
    let out = f.run(&mut f.cmd(&["profile", "overflow", "add", "X"]));
    assert!(out.status.success(), "overflow add X: {}", describe(&out));
}

/// The rotator swaps X out for Y while call 1 is failing, and its reading of
/// Y shows no room, as a plan login at 100% that still answers calls reads.
/// The step does not wait for X's reset: it retries on Y at once. This is
/// the behaviour test item 5 asks for.
#[test]
fn a_credit_spend_limit_then_a_swap_retries_on_the_new_login_without_waiting_for_the_reset() {
    let f = with_profiles();
    x_is_a_credit_login(&f);
    let _rotator = rotator_running(&f);
    let mut c = home_step(&f);
    c.env("LIMIT_CALLS", "1")
        .env("LIMIT_MESSAGE_1", SPEND_TWO_DAYS)
        .env("ROOM_ON_CALL", room_on_login(1, 5, false, "Y"));
    let out = f.run(&mut c);
    assert!(out.status.success(), "{}", describe(&out));
    assert_eq!(f.count("0"), 2, "the limit on X, then the retry on Y");
    let ev = events(&out);
    assert_eq!(
        ev,
        [
            SPEND_WAITING,
            SPEND_START,
            "end reason=login changed",
            "resume attempt=2",
        ],
        "{ev:?}"
    );
    assert_eq!(claude_stdout(&out), "attempt 2 output\n");
}

/// The swap comes while the step is already waiting, and the rotator records
/// no room on the new login. The wait has no deadline and ends on the login
/// change. The clock is real here, so only the swap can end the wait.
#[test]
fn a_credit_spend_limit_wait_ends_when_the_login_changes_during_it() {
    let f = with_profiles();
    x_is_a_credit_login(&f);
    let _rotator = rotator_running(&f);
    let mut c = home_step(&f);
    c.env("LIMIT_CALLS", "1")
        .env("LIMIT_MESSAGE_1", SPEND_TWO_DAYS);
    real_clock(&mut c);
    let out = run_with_a_swap_without_room_during_wait(&f, &mut c, "Y");
    assert!(out.status.success(), "{}", describe(&out));
    assert_eq!(f.count("0"), 2);
    let ev = events(&out);
    assert_eq!(
        ev,
        [
            SPEND_WAITING,
            SPEND_START,
            "end reason=login changed",
            "resume attempt=2",
        ],
        "{ev:?}"
    );
}

/// Plan logins are unchanged: the same spend limit met on X when X is a
/// plan login is a capacity wait for the stated reset, held to the spend
/// span, and the rotator's reading of room on Y ends it.
#[test]
fn a_plan_logins_far_spend_reset_is_still_a_capacity_wait_that_room_ends() {
    let f = with_profiles();
    let _rotator = rotator_running(&f);
    let mut c = home_step(&f);
    c.env("LIMIT_CALLS", "1")
        .env("LIMIT_MESSAGE_1", SPEND_TWO_DAYS)
        .env("ROOM_ON_CALL", room_on_login(1, 5, true, "Y"));
    let out = f.run(&mut c);
    assert!(out.status.success(), "{}", describe(&out));
    assert_eq!(f.count("0"), 2, "the limit on X, then the retry");
    let ev = events(&out);
    assert_eq!(ev.len(), 4, "{ev:?}");
    assert!(
        ev[0].starts_with("waiting_for_capacity reason=reset_too_far harness=claude until=2"),
        "{ev:?}"
    );
    assert!(
        ev[1].starts_with("start reason=usage_limit wait=capacity harness=claude reset=2")
            && ev[1].ends_with(" bound=reset+margin"),
        "{ev:?}"
    );
    assert!(ROTATOR_ENDINGS.contains(&ev[2].as_str()), "{ev:?}");
    assert_eq!(ev[3], "resume attempt=2", "{ev:?}");
}
