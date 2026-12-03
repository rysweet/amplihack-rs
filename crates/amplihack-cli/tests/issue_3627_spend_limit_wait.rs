//! Issue #3627, items 5 and 6: a step that meets a login's own spend limit
//! waits for that login to stop being live. A usage reading that shows room
//! does not end the wait. The stated reset ends it only when no login change
//! comes first.
//!
//! The stub `claude` and the step on `$HOME/.claude` are those of the #2857
//! tests. Call 1 runs on X and prints an individual spend limit whose weekly
//! window resets two days ahead. Nothing reads or writes a real login or a
//! real rotator, and everything runs on the fixture's virtual clock.

#![cfg(unix)]

use crate::issue_1618_fixture::{claude_stdout, describe, events};
use crate::issue_1618_wait_profiles::with_profiles;
use crate::issue_1801_capacity_wait::{
    real_clock, rotator_running, run_with_a_swap_without_room_during_wait,
};
use crate::issue_2857_limit_after_a_wait::{home_step, room_on_login};

/// An individual spend limit whose weekly window resets two days after the
/// fixture's clock (2026-10-18 08:00 -07:00).
const SPEND_TWO_DAYS: &str = "You've hit your individual spend limit · run /usage-credits to ask your admin for a higher limit · your weekly limit resets Oct 20, 2pm (America/Los_Angeles)";
const SPEND_WAITING: &str =
    "waiting_for_capacity reason=spend_limit harness=claude until=2026-10-20 14:02:00 -07:00";
const SPEND_START: &str = "start reason=spend_limit wait=login_change harness=claude \
                           reset=2026-10-20 14:00:00 -07:00 until=2026-10-20 14:02:00 -07:00 \
                           bound=reset+margin";

/// The rotator swaps X out for Y while call 1 is failing, and its reading of
/// Y shows no room, as a plan login at 100% that still answers calls reads.
/// The step does not wait for X's reset: it retries on Y at once.
#[test]
fn a_spend_limit_then_a_swap_retries_on_the_new_login_without_waiting_for_the_reset() {
    let f = with_profiles();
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
/// no room on the new login. The wait ends on the login change, long before
/// the stated reset. The clock is real here, so the reset is far ahead in
/// real time and only the swap can end the wait.
#[test]
fn a_spend_limit_wait_ends_when_the_login_changes_during_it() {
    let f = with_profiles();
    let _rotator = rotator_running(&f);
    let mut c = home_step(&f);
    c.env("LIMIT_CALLS", "1")
        .env("LIMIT_MESSAGE_1", SPEND_TWO_DAYS);
    real_clock(&mut c);
    let out = run_with_a_swap_without_room_during_wait(&f, &mut c, "Y");
    assert!(out.status.success(), "{}", describe(&out));
    assert_eq!(f.count("0"), 2);
    let ev = events(&out);
    assert_eq!(ev.len(), 4, "{ev:?}");
    assert!(
        ev[0].starts_with("waiting_for_capacity reason=spend_limit harness=claude until=2"),
        "{ev:?}"
    );
    assert!(
        ev[1].starts_with("start reason=spend_limit wait=login_change harness=claude reset=2"),
        "{ev:?}"
    );
    assert_eq!(ev[2], "end reason=login changed", "{ev:?}");
    assert_eq!(ev[3], "resume attempt=2", "{ev:?}");
}
