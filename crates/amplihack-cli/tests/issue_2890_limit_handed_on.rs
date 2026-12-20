//! Issues #2890, #2911 and #3997: a step's limit is handed to the rotator as
//! a one-time event. The step writes one hand-off file naming the login it
//! ran under and the limit kind, in `<root>/.auto-switch.d/rotate/handoff/`,
//! and the rotate ledger is not written. The next rotate cycle reads the
//! file, counts the login as having no room for that cycle, and removes it.
//!
//! - A limit of each kind hands on one event naming the login and the kind.
//!   Issue #3702: X is a plan login, so a spend message that states the
//!   weekly reset hands on the weekly limit.
//! - A step with no rotate ledger creates no rotate state.
//! - Handing on never delays, refuses or ends the step: an event that cannot
//!   be written leaves the wait as it would have been, and the step's exit
//!   code and wait lines are those of a step with no rotate ledger.

#![cfg(unix)]

use crate::issue_1618_fixture::{Fixture, LIMIT_TEXT, SPEND_TEXT, describe, events};
use crate::issue_1618_wait_profiles::with_profiles;
use crate::issue_1801_capacity_wait::{rotator_running, x_is_live};
use crate::issue_2882_spend_limit_capacity_wait::SPEND_FAR;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn rotate_dir(f: &Fixture) -> PathBuf {
    f.profiles.join(".auto-switch.d").join("rotate")
}

fn ledger_bytes(f: &Fixture) -> Vec<u8> {
    fs::read(rotate_dir(f).join("ledger.json")).unwrap()
}

/// The finished hand-off files, parsed.
fn handoffs(f: &Fixture) -> Vec<serde_json::Value> {
    let Ok(entries) = fs::read_dir(rotate_dir(f).join("handoff")) else {
        return Vec::new();
    };
    entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .map(|p| serde_json::from_slice(&fs::read(p).unwrap()).unwrap())
        .collect()
}

fn home_step(f: &Fixture, message: &str) -> Command {
    fs::create_dir_all(f.home.join(".claude")).unwrap();
    let mut c = f.step();
    c.env_remove("CLAUDE_CONFIG_DIR")
        .env("LIMIT_MESSAGE", message);
    c
}

/// Runs a `$HOME/.claude` step on the live login X that meets `message`,
/// and returns the fixture with the ledger as it was before the step.
fn limited_step(message: &str, login_change: bool) -> (Fixture, Vec<u8>) {
    let f = with_profiles();
    x_is_live(&f);
    let _rotator = rotator_running(&f);
    let before = ledger_bytes(&f);
    let mut c = home_step(&f, message);
    let out = if login_change {
        // The login-change wait has no deadline (issue #2911): the test
        // changes the login once it is under way.
        f.run_with_a_login_change_in(&f.home.join(".claude"), &mut c)
    } else {
        f.run(&mut c)
    };
    assert_eq!(handoffs(&f).len(), 1, "{}", describe(&out));
    (f, before)
}

#[test]
fn each_limit_kind_hands_on_one_event_and_leaves_the_ledger_alone() {
    for (message, word, change) in [
        (LIMIT_TEXT, "session", false),
        (SPEND_FAR, "weekly", false),
        (SPEND_TEXT, "spend", true),
    ] {
        let (f, before) = limited_step(message, change);
        let h = &handoffs(&f)[0];
        assert_eq!(h["login"], "X", "{h}");
        assert_eq!(h["kind"], word, "{h}");
        assert_eq!(
            ledger_bytes(&f),
            before,
            "{word}: the ledger is not written"
        );
    }
}

#[test]
fn a_step_with_no_rotate_ledger_creates_none() {
    let f = with_profiles();
    let out = f.run(&mut home_step(&f, SPEND_FAR));
    assert!(
        !rotate_dir(&f).join("ledger.json").exists(),
        "{}",
        describe(&out)
    );
    assert!(handoffs(&f).is_empty(), "{}", describe(&out));
}

/// The event fails open: when the hand-off cannot be written the wait is
/// planned exactly as it would have been. `note_limit` returns `()` so that
/// no caller can read its outcome.
#[test]
fn an_event_that_could_not_be_written_still_plans_the_wait() {
    let f = with_profiles();
    x_is_live(&f);
    let _rotator = rotator_running(&f);
    // A file where the hand-off folder belongs: the writer cannot create it.
    fs::write(rotate_dir(&f).join("handoff"), "").unwrap();
    let unwritten = f.run(&mut home_step(&f, SPEND_FAR));
    let plain = with_profiles();
    let without = plain.run(&mut home_step(&plain, SPEND_FAR));
    assert_eq!(
        events(&unwritten),
        events(&without),
        "{}\n{}",
        describe(&unwritten),
        describe(&without)
    );
    assert_eq!(unwritten.status.code(), without.status.code());
}

/// The emitter cannot delay, refuse or end a step: the same step, once on a
/// root holding a rotate ledger to hand an event to and once on a root
/// holding none, ends with the same code and writes the same wait lines.
#[test]
fn handing_on_the_limit_does_not_change_the_steps_exit_code() {
    let recorded = with_profiles();
    x_is_live(&recorded);
    let with = recorded.run(&mut home_step(&recorded, SPEND_FAR));
    assert_eq!(
        handoffs(&recorded).len(),
        1,
        "the event was written, so the comparison means something: {}",
        describe(&with)
    );
    let plain = with_profiles();
    let without = plain.run(&mut home_step(&plain, SPEND_FAR));
    assert!(!rotate_dir(&plain).join("ledger.json").exists());
    assert_eq!(
        with.status.code(),
        without.status.code(),
        "{}\n{}",
        describe(&with),
        describe(&without)
    );
    assert_eq!(
        events(&with),
        events(&without),
        "{}\n{}",
        describe(&with),
        describe(&without)
    );
}
