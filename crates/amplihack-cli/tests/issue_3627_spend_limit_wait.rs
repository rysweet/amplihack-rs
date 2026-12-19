//! Issues #3627 and #3997: a step whose attempt met a spend limit on a
//! credit login takes the wait a plan login takes. No stored mark on the
//! login can end that wait: the limit is handed to the rotator as a
//! one-time event, so the step waits for the stated reset, or for a reading
//! of room. A plan login's spend limit is unchanged and keeps its capacity
//! wait, which a reading of room ends.
//!
//! The stub `claude` and the step on `$HOME/.claude` are those of the #2857
//! tests; the inherited-profile step is the #1618 one. Call 1 runs on X and
//! prints an individual spend limit whose weekly window resets two days
//! ahead. X is a credit login when `overflow=` marks it. Nothing reads or
//! writes a real login or a real rotator. Everything runs on the fixture's
//! virtual clock, except where a test says it runs on the real one.

#![cfg(unix)]

use crate::issue_1618_fixture::{Fixture, claude_stdout, describe, events, private_file};
use crate::issue_1618_wait_profiles::{switch_on, with_profiles};
use crate::issue_1801_capacity_wait::{
    OLD_CYCLE, ROTATOR_ENDINGS, readings_with_room, real_clock, real_now, rotator_running,
    run_during_wait, write_cycle,
};
use crate::issue_2857_limit_after_a_wait::{home_step, room_on_login};
use std::path::Path;
use std::process::Command;

/// An individual spend limit whose weekly window resets two days after the
/// fixture's clock (2026-10-18 08:00 -07:00).
const SPEND_TWO_DAYS: &str = "You've hit your individual spend limit · run /usage-credits to ask your admin for a higher limit · your weekly limit resets Oct 20, 2pm (America/Los_Angeles)";

/// Marks X as a credit login: an entry of the `overflow=` order.
fn x_is_a_credit_login(f: &Fixture) {
    let out = f.run(&mut f.cmd(&["profile", "overflow", "add", "X"]));
    assert!(out.status.success(), "overflow add X: {}", describe(&out));
}

/// The limit hand-offs under `profiles` that name X.
fn handed_on_for_x(profiles: &Path) -> usize {
    let dir = profiles.join(".auto-switch.d/rotate/handoff");
    std::fs::read_dir(dir).map_or(0, |d| {
        d.filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().starts_with("X."))
            .count()
    })
}

/// The rotator swaps X out for Y while call 1 is failing, and its reading of
/// Y shows no room. Since #3783 a swap during the attempt is a move: the
/// limit cannot be told to belong to X, so the step hands nothing on for X
/// and waits as for an unknown login. That is a capacity wait for the stated
/// reset, which here runs to its deadline on the virtual clock before the
/// step retries.
#[test]
fn a_credit_spend_limit_after_a_swap_during_the_attempt_waits_as_for_an_unknown_login() {
    let f = with_profiles();
    x_is_a_credit_login(&f);
    let _rotator = rotator_running(&f);
    let mut c = home_step(&f);
    c.env("LIMIT_CALLS", "1")
        .env("LIMIT_MESSAGE_1", SPEND_TWO_DAYS)
        .env("ROOM_ON_CALL", room_on_login(1, 5, false, "Y"));
    let out = f.run(&mut c);
    assert!(out.status.success(), "{}", describe(&out));
    assert_eq!(f.count("0"), 2, "the limit, then the retry on Y");
    let ev = events(&out);
    assert!(
        ev[0].starts_with("waiting_for_capacity reason=reset_too_far harness=claude until=2"),
        "a capacity wait with a deadline, not the credit wait: {ev:?}"
    );
    assert!(
        ev.iter().all(|e| !e.contains("wait=login_change")),
        "no login-change wait: {ev:?}"
    );
    assert!(
        ev.iter().any(|e| e.contains(" limit=unknown ")),
        "a wait for an unknown login: {ev:?}"
    );
    assert_eq!(
        ev.last().map(String::as_str),
        Some("resume attempt=2"),
        "{ev:?}"
    );
    assert_eq!(
        handed_on_for_x(&f.profiles),
        0,
        "nothing is handed on for X"
    );
    assert_eq!(claude_stdout(&out), "attempt 2 output\n");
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
            && ev[1].contains(" bound=reset+margin "),
        "{ev:?}"
    );
    assert!(ROTATOR_ENDINGS.contains(&ev[2].as_str()), "{ev:?}");
    assert_eq!(ev[3], "resume attempt=2", "{ev:?}");
}

/// A step under the inherited profile X, with auto-switch off, whose call 1
/// meets `message`.
fn inherited_x_step(f: &Fixture, message: &str) -> Command {
    let mut c = f.step();
    c.env("AMPLIHACK_CLAUDE_PROFILE", "X")
        .env("CLAUDE_CONFIG_DIR", f.profiles.join("X"))
        .env("AMPLIHACK_CLAUDE_AUTO_SWITCH", "0")
        .env("LIMIT_PROFILE", "X")
        .env("LIMIT_CALLS", "1")
        .env("LIMIT_MESSAGE", message);
    c
}

/// With no rotator running, a step under an inherited credit profile keeps
/// the plan-login wait: the two-day reset is a capacity wait held to its
/// reset, and here, with auto-switch off for the step and no other login,
/// it runs to that reset on the virtual clock and the step retries under X.
/// Run once with no rotate ledger, and once with a ledger and the settings
/// file turning rotation on, where the step hands its limit on as an event.
/// The run is bounded by the shared ceiling, so a wait with no deadline
/// fails the test rather than hanging it.
#[test]
fn a_step_under_an_inherited_credit_profile_with_no_rotator_keeps_the_capacity_wait() {
    for ledger in [false, true] {
        let f = with_profiles();
        x_is_a_credit_login(&f);
        if ledger {
            switch_on(&f);
            write_cycle(&f.profiles, "Y", OLD_CYCLE);
        }
        let mut c = inherited_x_step(&f, SPEND_TWO_DAYS);
        let out = f.run_watching(&mut c, |_| {});
        assert!(out.status.success(), "ledger {ledger}: {}", describe(&out));
        assert_eq!(f.count("0"), 2, "the limit on X, then the retry on X");
        for n in [1, 2] {
            assert_eq!(f.call("0", n)["PROFILE"], "X", "call {n}");
        }
        let ev = events(&out);
        assert_eq!(ev.len(), 4, "ledger {ledger}: {ev:?}");
        assert!(
            ev[0].starts_with("waiting_for_capacity reason=reset_too_far harness=claude until=2"),
            "a capacity wait with a deadline, not a login-change wait: {ev:?}"
        );
        assert!(
            ev[1].starts_with("start reason=usage_limit wait=capacity harness=claude reset=2")
                && ev[1].contains(" bound=reset+margin "),
            "{ev:?}"
        );
        assert_eq!(ev[2], "end reason=reset reached", "{ev:?}");
        assert_eq!(ev[3], "resume attempt=2", "{ev:?}");
        // Issue #3997: a spend limit on a credit login is a one-time event,
        // handed on when a ledger exists; nothing in it ends the wait.
        assert_eq!(handed_on_for_x(&f.profiles), usize::from(ledger));
    }
}

// --- a credit login's spend limit takes the plan login's wait -----------

/// The 30 November message: a spend limit that names the Fable limit, read
/// on the fixture's clock as 49 days away.
const FABLE: &str = "You\u{2019}ve hit your org\u{2019}s monthly spend limit \u{b7} 5 of 5 used \u{b7} your Fable limit resets Dec 6, 5pm (UTC). Switch to another model to continue.";
/// A spend limit whose weekly reset is 67 days after the fixture's clock.
const SPEND_BEYOND_SPAN: &str = "You've hit your individual spend limit · run /usage-credits to ask your admin for a higher limit · your weekly limit resets Dec 24, 2pm (America/Los_Angeles)";

/// A spend limit whose session window, stated in UTC with its date, reset
/// two to three minutes before now on the real clock: a reset already
/// reached, which the reader keeps for ten minutes.
fn spend_reset_already_reached() -> String {
    let at = chrono::DateTime::from_timestamp(real_now() - 120, 0).expect("the real clock");
    let when = at.format("%b %-d, %H:%M");
    format!(
        "You've hit your org's monthly spend limit · run /usage-credits to raise it, or visit claude.ai/admin-settings/usage · your session limit resets {when} (UTC)"
    )
}

/// A step under an inherited credit profile, with a running rotator, meets
/// a spend limit on X: the Fable limit, and a reset beyond 62 days. The step
/// takes the plan login's wait: a capacity wait with a deadline at the
/// stated reset (held to 62 days), which a reading of room also ends. Here
/// nothing reads room, so it runs to that reset on the virtual clock and the
/// step retries under X. A login-change wait would have no deadline and
/// nothing to end it, and the run would fail at the shared ceiling.
#[test]
fn an_inherited_credit_profiles_spend_limit_waits_to_its_reset() {
    for message in [FABLE, SPEND_BEYOND_SPAN] {
        let f = with_profiles();
        x_is_a_credit_login(&f);
        switch_on(&f);
        write_cycle(&f.profiles, "Y", OLD_CYCLE);
        let _rotator = rotator_running(&f);
        let mut c = inherited_x_step(&f, message);
        let out = f.run_watching(&mut c, |_| {});
        assert!(out.status.success(), "{message}: {}", describe(&out));
        assert_eq!(f.count("0"), 2, "{message}: the limit on X, then the retry");
        for n in [1, 2] {
            assert_eq!(f.call("0", n)["PROFILE"], "X", "{message}: call {n}");
        }
        let ev = events(&out);
        assert_eq!(ev.len(), 4, "{message}: {ev:?}");
        assert!(
            ev[0].starts_with("waiting_for_capacity reason=reset_too_far harness=claude until=2"),
            "a capacity wait with a deadline, not a login-change wait: {ev:?}"
        );
        assert!(
            ev[1].starts_with("start reason=usage_limit wait=capacity harness=claude reset=2")
                && ev[1].contains(" bound=reset+margin "),
            "{ev:?}"
        );
        assert_eq!(ev[2], "end reason=reset reached", "{ev:?}");
        assert_eq!(ev[3], "resume attempt=2", "{ev:?}");
    }
}

/// The auto-switch readings with Y, the one plan login, at 100% of its
/// session window and no reading of X, stamped `at`: X runs, and Y is no
/// login to move to until a later reading shows room on it.
fn y_is_full(profiles: &Path, at: i64) {
    let reading = serde_json::json!({
        "five_hour": {"used_percentage": 100.0, "resets_at": at + 3600},
        "seven_day": {"used_percentage": 5.0, "resets_at": at + 86_400},
        "observed_at": at,
        "source": "statusline",
    });
    let body = serde_json::json!({"version": 1, "accounts": {"Y": reading}});
    private_file(
        &profiles.join(".auto-switch.d").join("usage.json"),
        &body.to_string(),
    );
}

/// A stated reset already reached. The step under the inherited credit
/// profile X, with auto-switch on and a running rotator, meets the limit on
/// X while Y, the one other login, reads full, so there is no login to move
/// to. The step takes the plan login's wait, a capacity wait with no
/// deadline (`passed_reset`), which a reading of room ends: a reading during
/// the wait shows room on Y, the wait ends `login capacity`, and the step
/// retries under Y. The clock is real, so only the reading can end the wait.
#[test]
fn an_inherited_credit_profiles_spend_limit_with_a_reset_already_reached_waits_for_room() {
    let f = with_profiles();
    x_is_a_credit_login(&f);
    switch_on(&f);
    write_cycle(&f.profiles, "Y", OLD_CYCLE);
    y_is_full(&f.profiles, real_now());
    let _rotator = rotator_running(&f);
    let mut c = inherited_x_step(&f, &spend_reset_already_reached());
    c.env("AMPLIHACK_CLAUDE_AUTO_SWITCH", "1");
    real_clock(&mut c);
    let profiles = f.profiles.clone();
    let out = run_during_wait(&f, &mut c, move || {
        readings_with_room(&profiles, real_now());
    });
    assert!(out.status.success(), "{}", describe(&out));
    assert_eq!(f.count("0"), 2, "{}", describe(&out));
    assert_eq!(
        f.call("0", 1)["PROFILE"],
        "X",
        "the inherited credit profile"
    );
    assert_eq!(f.call("0", 2)["PROFILE"], "Y", "the login with room");
    let ev = events(&out);
    assert_eq!(ev.len(), 4, "{ev:?}");
    assert_eq!(
        ev[0], "waiting_for_capacity reason=passed_reset harness=claude until=none",
        "a capacity wait, not a login-change wait: {ev:?}"
    );
    assert!(
        ev[1].starts_with("start reason=usage_limit wait=capacity harness=claude reset=")
            && ev[1].contains(" until=none bound=none "),
        "{ev:?}"
    );
    assert_eq!(ev[2..], ["end reason=login capacity", "resume attempt=2"]);
}
