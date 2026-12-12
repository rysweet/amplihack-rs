//! Issue #3627, items 5 and 6 and the owner's rule of 3 December: a
//! `$HOME/.claude` step whose attempt started on a credit login and met that
//! login's spend limit waits for the login to stop being live, or for the
//! block on it to stop standing, and for nothing else. A usage reading that
//! shows room does not end the wait, and neither does the date in the
//! message: the wait has no deadline. A step under an inherited profile
//! that is a credit login waits for the block's end alone, because the
//! rotator never swaps that profile's folder; with no rotator running, so
//! nothing that would lift the block, it keeps the capacity wait a plan
//! login takes. A plan login's spend limit is unchanged and keeps its
//! capacity wait, which a reading of room ends. So does a credit login's
//! spend limit that writes no block there (one naming a model, a stated
//! reset already reached or more than 62 days away): no block's end could
//! end a wait for one.
//!
//! The stub `claude` and the step on `$HOME/.claude` are those of the #2857
//! tests; the inherited-profile step is the #1618 one. Call 1 runs on X and
//! prints an individual spend limit whose weekly window resets two days
//! ahead. X is a credit login when `overflow=` marks it. Nothing reads or
//! writes a real login or a real rotator. Everything runs on the fixture's
//! virtual clock, except where a test says it runs on the real one.

#![cfg(unix)]

use crate::issue_1618_fixture::{
    Fixture, SPEND_TEXT, claude_stdout, describe, events, private_file,
};
use crate::issue_1618_wait_profiles::{switch_on, with_profiles};
use crate::issue_1801_capacity_wait::{
    OLD_CYCLE, ROTATOR_ENDINGS, readings_with_room, real_clock, real_now, rotator_running,
    run_during_wait, run_with_a_swap_without_room_during_wait, write_cycle,
};
use crate::issue_2857_limit_after_a_wait::{home_step, room_on_login};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

/// An individual spend limit whose weekly window resets two days after the
/// fixture's clock (2026-10-18 08:00 -07:00).
const SPEND_TWO_DAYS: &str = "You've hit your individual spend limit · run /usage-credits to ask your admin for a higher limit · your weekly limit resets Oct 20, 2pm (America/Los_Angeles)";
/// An individual spend limit whose weekly window resets two hours from now
/// on the real clock, stated in UTC. On the real clock the dated reset of
/// [`SPEND_TWO_DAYS`] falls next year, beyond the span a block may cover, so
/// it would write no block.
fn spend_in_two_hours() -> String {
    let at = real_now() + 2 * 3600;
    let (h, m) = ((at % 86_400) / 3600, (at % 3600) / 60);
    format!(
        "You've hit your individual spend limit · run /usage-credits to ask your admin for a higher limit · your weekly limit resets {h:02}:{m:02} (UTC)"
    )
}

/// A credit login's spend-limit wait: no deadline, and no reset read from
/// the message.
const SPEND_WAITING: &str = "waiting_for_capacity reason=spend_limit harness=claude until=none";
const SPEND_START: &str = "start reason=spend_limit wait=login_change harness=claude \
                           reset=none until=none bound=none limit=spend ends_on=login_change";

/// Marks X as a credit login: an entry of the `overflow=` order.
fn x_is_a_credit_login(f: &Fixture) {
    let out = f.run(&mut f.cmd(&["profile", "overflow", "add", "X"]));
    assert!(out.status.success(), "overflow add X: {}", describe(&out));
}

/// The rotator swaps X out for Y while call 1 is failing, and its reading of
/// Y shows no room. Since #3783 a swap during the attempt is a move: the
/// limit cannot be told to belong to X, so the step writes no block on X,
/// does not take the credit login's wait for a login change, and waits as
/// for an unknown login. That is a capacity wait for the stated reset, which
/// here runs to its deadline on the virtual clock before the step retries.
/// #3627's credit wait still applies when the swap comes during the wait
/// (the next test).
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
    assert!(no_block_on_x(&f.profiles), "no block on X");
    assert_eq!(claude_stdout(&out), "attempt 2 output\n");
}

/// The swap comes while the step is already waiting, and the rotator records
/// no room on the new login. The wait has no deadline and ends on the login
/// change. The clock is real here, so only the swap can end the wait. The
/// reset is stated two hours ahead on that clock, so the limit writes its
/// block on X and earns the credit wait; a dated reset more than 62 days
/// ahead writes none and takes the plan login's wait instead (below).
#[test]
fn a_credit_spend_limit_wait_ends_when_the_login_changes_during_it() {
    let f = with_profiles();
    x_is_a_credit_login(&f);
    let _rotator = rotator_running(&f);
    let mut c = home_step(&f);
    c.env("LIMIT_CALLS", "1")
        .env("LIMIT_MESSAGE_1", spend_in_two_hours());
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

/// Crusty's finding on #3634, with the maintainer's ruling that it is in
/// scope: a step under an inherited profile that is a credit login waits for
/// the block its spend limit wrote on X to stop standing, and not for the
/// date in the message. The rotator runs, with Y live in `~/.claude` and
/// rotation on in the settings file, and never swaps X's folder; the step
/// itself has auto-switch off. The rotator's lift, after an accepted call on
/// X, ends the wait while the block still stands, and the step retries under
/// X. Run once with a reset stated two hours ahead and once with no reset
/// stated. The clock is real, so only the lift can end the wait; the run is
/// bounded by the shared ceiling, so a wait the lift does not end fails the
/// test rather than hanging it.
#[test]
fn a_step_under_an_inherited_credit_profile_waits_for_the_lift_and_not_the_date() {
    for message in [spend_in_two_hours(), SPEND_TEXT.to_string()] {
        let f = with_profiles();
        x_is_a_credit_login(&f);
        switch_on(&f);
        write_cycle(&f.profiles, "Y", OLD_CYCLE);
        let _rotator = rotator_running(&f);
        let mut c = inherited_x_step(&f, &message);
        real_clock(&mut c);
        let profiles = f.profiles.clone();
        let out = run_during_wait(&f, &mut c, move || lift_the_block_on_x(&profiles, "Y"));
        assert!(out.status.success(), "{message}: {}", describe(&out));
        assert_eq!(
            f.count("0"),
            2,
            "{message}: the limit on X, then the retry on X"
        );
        for n in [1, 2] {
            assert_eq!(f.call("0", n)["PROFILE"], "X", "{message}: call {n}");
        }
        let ev = events(&out);
        assert_eq!(
            ev,
            [
                SPEND_WAITING,
                SPEND_START,
                "end reason=block lifted",
                "resume attempt=2",
            ],
            "{message}: {ev:?}"
        );
    }
}

/// With no rotator running, nothing would lift the block on X, so nothing
/// could end a wait for its end under an inherited profile. Such a step
/// keeps the plan-login wait: the two-day reset is a capacity wait held to
/// its reset, and here, with auto-switch off for the step and no other
/// login, it runs to that reset on the virtual clock and the step retries
/// under X. Run once with no rotate ledger, and once with a ledger and the
/// settings file turning rotation on, where the step's limit writes its
/// block on X and that block stands throughout: the step's own block does
/// not make the wait one for its end. The run is bounded by the shared
/// ceiling, so a wait with no deadline fails the test rather than hanging
/// it.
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
        if ledger {
            assert!(block_on_x_stands(&f.profiles), "the step's block on X");
        }
    }
}

/// Whether the rotate ledger under `profiles` holds a block on X that
/// stands on the real clock.
fn block_on_x_stands(profiles: &Path) -> bool {
    let ledger = profiles
        .join(".auto-switch.d")
        .join("rotate")
        .join("ledger.json");
    let raw = fs::read_to_string(&ledger).expect("the rotate ledger");
    let l: serde_json::Value = serde_json::from_str(&raw).unwrap();
    l["overflow_blocked"]["X"]["until"]
        .as_i64()
        .is_some_and(|u| u > real_now())
}

/// Rewrites the rotate ledger under `profiles` as the rotator saves it after
/// an accepted call on X lifted the step's block: X still live, the cycle
/// stayed, and no block on X.
fn x_stays_with_its_block_lifted(profiles: &Path) {
    lift_the_block_on_x(profiles, "X");
}

/// Rewrites the rotate ledger under `profiles` as the rotator saves it after
/// an accepted call on X lifted the step's block: `live` live, the cycle
/// stayed, and no block on X. The block the step wrote must stand until
/// then. Every other field is kept as the step left it, and the file is
/// replaced in one step, so the wait never reads half of it.
fn lift_the_block_on_x(profiles: &Path, live: &str) {
    let ledger = profiles
        .join(".auto-switch.d")
        .join("rotate")
        .join("ledger.json");
    let raw = fs::read_to_string(&ledger).expect("the rotate ledger");
    let mut l: serde_json::Value = serde_json::from_str(&raw).unwrap();
    let until = l["overflow_blocked"]["X"]["until"].as_i64();
    assert!(
        until.is_some_and(|u| u > real_now()),
        "the step's limit blocked X, and the block stands: {l}"
    );
    l["overflow_blocked"].as_object_mut().unwrap().remove("X");
    let at = real_now();
    l["last_cycle"] = serde_json::json!({
        "at": at, "measured_at": at, "outcome": "stayed", "live_room": false,
    });
    assert_eq!(l["live"], live);
    let tmp = ledger.with_extension("tmp");
    fs::write(&tmp, l.to_string()).unwrap();
    fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600)).unwrap();
    fs::rename(&tmp, &ledger).unwrap();
}

/// Crusty's finding on #3634: the rotator cannot move off X, a later call on
/// X is accepted, and the block on X ends while X stays live. The wait ends
/// at that write, `block lifted`, and the step retries on X. The limit states
/// no reset, so the block runs to the month's end and is valid on the real
/// clock this test runs on; only the lift can end the wait.
#[test]
fn a_credit_spend_limit_wait_ends_when_an_accepted_call_lifts_the_block() {
    let f = with_profiles();
    x_is_a_credit_login(&f);
    let _rotator = rotator_running(&f);
    let mut c = home_step(&f);
    c.env("LIMIT_CALLS", "1").env("LIMIT_MESSAGE_1", SPEND_TEXT);
    real_clock(&mut c);
    let profiles = f.profiles.clone();
    let out = run_during_wait(&f, &mut c, move || x_stays_with_its_block_lifted(&profiles));
    assert!(out.status.success(), "{}", describe(&out));
    assert_eq!(f.count("0"), 2, "the limit on X, then the retry on X");
    let ev = events(&out);
    assert_eq!(
        ev,
        [
            SPEND_WAITING,
            SPEND_START,
            "end reason=block lifted",
            "resume attempt=2",
        ],
        "{ev:?}"
    );
    assert_eq!(claude_stdout(&out), "attempt 2 output\n");
}

// --- a credit login's spend limit that writes no block ----------------------

/// The 30 November message: a spend limit that names the Fable limit, read
/// on the fixture's clock as 49 days away. A limit on one model writes no
/// block on the login.
const FABLE: &str = "You\u{2019}ve hit your org\u{2019}s monthly spend limit \u{b7} 5 of 5 used \u{b7} your Fable limit resets Dec 6, 5pm (UTC). Switch to another model to continue.";
/// A spend limit whose weekly reset is 67 days after the fixture's clock:
/// beyond the 62 days a block may cover, so it writes no block.
const SPEND_BEYOND_SPAN: &str = "You've hit your individual spend limit · run /usage-credits to ask your admin for a higher limit · your weekly limit resets Dec 24, 2pm (America/Los_Angeles)";

/// A spend limit whose session window, stated in UTC with its date, reset
/// two to three minutes before now on the real clock: a reset already
/// reached, which the reader keeps for ten minutes, so it writes no block.
fn spend_reset_already_reached() -> String {
    let at = chrono::DateTime::from_timestamp(real_now() - 120, 0).expect("the real clock");
    let when = at.format("%b %-d, %H:%M");
    format!(
        "You've hit your org's monthly spend limit · run /usage-credits to raise it, or visit claude.ai/admin-settings/usage · your session limit resets {when} (UTC)"
    )
}

/// The rotate ledger under `profiles` holds no block on X: the step's limit
/// wrote none.
fn no_block_on_x(profiles: &Path) -> bool {
    let ledger = profiles
        .join(".auto-switch.d")
        .join("rotate")
        .join("ledger.json");
    let raw = fs::read_to_string(&ledger).expect("the rotate ledger");
    let l: serde_json::Value = serde_json::from_str(&raw).unwrap();
    l["overflow_blocked"].get("X").is_none()
}

/// Crusty's finding on #3634 (`credit-spend-wait-chosen-with-no-block`): a
/// step under an inherited credit profile, with a running rotator that
/// would lift a block, meets a spend limit that writes no block on X: the
/// Fable limit, and a reset beyond the 62-day span. No block's end could end
/// a wait for one, so the step takes the plan login's wait: a capacity wait
/// with a deadline at the stated reset (held to 62 days), which a reading of
/// room also ends. Here nothing reads room, so it runs to that reset on the
/// virtual clock and the step retries under X. A login-change wait would
/// have no deadline and nothing to end it, and the run would fail at the
/// shared ceiling. Checked by the wait records and by the ledger.
#[test]
fn an_inherited_credit_profiles_spend_limit_that_writes_no_block_waits_to_its_reset() {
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
        assert!(no_block_on_x(&f.profiles), "{message}: no block on X");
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

/// The same finding, for a stated reset already reached. The step under the
/// inherited credit profile X, with auto-switch on and a running rotator
/// that would lift a block, meets the limit on X while Y, the one other
/// login, reads full, so there is no login to move to. The limit writes no
/// block. The step takes the plan login's wait, a capacity wait with no
/// deadline (`passed_reset`), which a reading of room ends: a reading during
/// the wait shows room on Y, the wait ends `login capacity`, and the step
/// retries under Y. A login-change wait reads no room, so it would not have
/// ended, and the run would fail at the shared ceiling. The clock is real,
/// so only the reading can end the wait.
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
    assert!(no_block_on_x(&f.profiles), "no block on X");
}
