//! Issue #3768, R3: a `$HOME/.claude` step whose attempt started on the
//! credit login X and met the Fable limit waits for the stated reset, and
//! also ends when the live login changes to one with no record for Fable,
//! or when X's record for Fable ends. A change to a login that holds such a
//! record does not end it. A limit naming no model is unchanged.
//!
//! The stub `claude`, the step and the rotate ledger are those of the #2857
//! and #3627 tests. The test stands in for the rotator by rewriting the
//! ledger during the wait. The clock is real and the reset two hours ahead,
//! so only the ledger writes can end the wait; the shared ceiling bounds a
//! wait they do not end. The last test runs with no rotator, where the
//! ledger's `live` is not kept current and the record holds nothing back.

#![cfg(unix)]

use crate::issue_1618_fixture::{Fixture, SPEND_TEXT, describe, events, private_file};
use crate::issue_1618_wait_profiles::with_profiles;
use crate::issue_1801_capacity_wait::{real_clock, real_now, rotator_running, run_during_wait};
use crate::issue_2857_limit_after_a_wait::home_step;
use crate::support::wait::wait_until;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// The Fable limit, with a reset two hours ahead on the real clock.
fn fable_in_two_hours() -> String {
    let at = chrono::DateTime::from_timestamp(real_now() + 2 * 3600, 0).expect("the real clock");
    format!(
        "You\u{2019}ve hit your org\u{2019}s monthly spend limit \u{b7} 5 of 5 used \u{b7} your Fable limit resets {} (UTC). Switch to another model to continue.",
        at.format("%b %-d, %H:%M")
    )
}

fn ledger_path(profiles: &Path) -> PathBuf {
    profiles
        .join(".auto-switch.d")
        .join("rotate")
        .join("ledger.json")
}

fn read_ledger(profiles: &Path) -> serde_json::Value {
    let raw = fs::read_to_string(ledger_path(profiles)).expect("the rotate ledger");
    serde_json::from_str(&raw).unwrap()
}

/// Rewrites the ledger as a rotator cycle at the real time would: `live`
/// is live, with `room` recorded for it, and `edit` applied to the rest.
/// Replaced in one rename, so the wait never reads half of it.
fn rotator_writes(
    profiles: &Path,
    live: &str,
    room: bool,
    edit: impl FnOnce(&mut serde_json::Value),
) {
    let mut l = read_ledger(profiles);
    let at = real_now();
    let outcome = if l["live"] == live {
        "stayed"
    } else {
        "swapped"
    };
    l["live"] = live.into();
    l["last_cycle"] = serde_json::json!({
        "at": at, "measured_at": at, "outcome": outcome, "live_room": room,
    });
    edit(&mut l);
    let tmp = ledger_path(profiles).with_extension("tmp");
    private_file(&tmp, &l.to_string());
    fs::rename(&tmp, ledger_path(profiles)).unwrap();
}

/// A standing credit record for Fable on `login`, as a step writes one.
fn fable_record_on(l: &mut serde_json::Value, login: &str) {
    let at = real_now();
    l["model_limits"][login]["Fable"] = serde_json::json!({
        "at": at, "until": at + 3 * 3600, "stated": true, "credit": true,
    });
}

/// The ledger holds the step's credit record for Fable on X, standing.
fn assert_x_has_a_credit_fable_record(profiles: &Path) {
    let l = read_ledger(profiles);
    let rec = &l["model_limits"]["X"]["Fable"];
    assert_eq!(rec["credit"], true, "{l}");
    assert!(rec["until"].as_i64().is_some_and(|u| u > real_now()), "{l}");
    assert!(
        l["overflow_blocked"].get("X").is_none(),
        "no block on X: {l}"
    );
}

/// The step on `$HOME/.claude`, with X live and a credit login, whose
/// first call meets `message`.
fn credit_step(f: &Fixture, message: &str) -> Command {
    let out = f.run(&mut f.cmd(&["profile", "overflow", "add", "X"]));
    assert!(out.status.success(), "overflow add X: {}", describe(&out));
    let mut c = home_step(f);
    c.env("LIMIT_CALLS", "1").env("LIMIT_MESSAGE_1", message);
    real_clock(&mut c);
    c
}

/// [`credit_step`] on a host whose rotator is rotating logins: it holds the
/// rotator's lock and auto-switch is on, so the ledger's `live` follows
/// `$HOME/.claude`.
fn rotated_step(f: &Fixture, message: &str) -> (fs::File, Command) {
    let rotator = rotator_running(f);
    let mut c = credit_step(f, message);
    c.env("AMPLIHACK_CLAUDE_AUTO_SWITCH", "1");
    (rotator, c)
}

/// During the wait, the rotator swaps to Z, which holds a Fable record, with
/// room recorded. After a second the step has made no new call. Then it
/// swaps to Y, which holds none.
fn swap_to_z_then_y(f: &Fixture, c: &mut Command) -> Output {
    let (profiles, records) = (f.profiles.clone(), f.records.clone());
    run_during_wait(f, c, move || {
        assert_x_has_a_credit_fable_record(&profiles);
        rotator_writes(&profiles, "Z", true, |l| fable_record_on(l, "Z"));
        let at = real_now();
        wait_until("a second after the swap to Z", || real_now() > at + 1);
        let calls = fs::read_to_string(records.join("count.0")).unwrap();
        assert_eq!(calls.trim(), "1", "the swap to Z ended the wait");
        rotator_writes(&profiles, "Y", true, |_| {});
    })
}

fn last_two(ev: &[String]) -> &[String] {
    &ev[ev.len().saturating_sub(2)..]
}

#[test]
fn a_swap_to_a_login_with_a_fable_record_holds_the_wait_and_one_without_ends_it() {
    let f = with_profiles();
    let (_rotator, mut c) = rotated_step(&f, &fable_in_two_hours());
    let out = swap_to_z_then_y(&f, &mut c);
    assert!(out.status.success(), "{}", describe(&out));
    assert_eq!(f.count("0"), 2, "the limit on X, then one retry");
    let ev = events(&out);
    assert!(ev[0].starts_with("start "), "{ev:?}");
    assert_eq!(last_two(&ev)[1], "resume attempt=2", "{ev:?}");
    assert_eq!(
        ev.iter().filter(|l| l.starts_with("end ")).count(),
        1,
        "{ev:?}"
    );
}

#[test]
fn the_wait_ends_when_the_record_on_x_ends() {
    let f = with_profiles();
    let (_rotator, mut c) = rotated_step(&f, &fable_in_two_hours());
    let profiles = f.profiles.clone();
    let out = run_during_wait(&f, &mut c, move || {
        assert_x_has_a_credit_fable_record(&profiles);
        // An accepted Fable call ended it; X stays live with no room.
        rotator_writes(&profiles, "X", false, |l| {
            l["model_limits"].as_object_mut().unwrap().remove("X");
        });
    });
    assert!(out.status.success(), "{}", describe(&out));
    assert_eq!(f.count("0"), 2, "the limit on X, then the retry on X");
    let ev = events(&out);
    assert_eq!(
        last_two(&ev),
        ["end reason=record ended", "resume attempt=2"],
        "{ev:?}"
    );
}

/// A spend limit naming no model takes the #3627 wait as on main: a swap
/// ends it at once, whatever records the new login holds.
#[test]
fn a_limit_naming_no_model_still_ends_on_any_swap() {
    let f = with_profiles();
    let (_rotator, mut c) = rotated_step(&f, SPEND_TEXT);
    let profiles = f.profiles.clone();
    let out = run_during_wait(&f, &mut c, move || {
        rotator_writes(&profiles, "Z", false, |l| fable_record_on(l, "Z"));
    });
    assert!(out.status.success(), "{}", describe(&out));
    assert_eq!(f.count("0"), 2, "the limit on X, then the retry");
    let ev = events(&out);
    assert_eq!(
        last_two(&ev),
        ["end reason=login changed", "resume attempt=2"],
        "{ev:?}"
    );
}

/// With no rotator running, the ledger's `live` is not kept current, so the
/// record holds nothing back: room recorded with Z live, though Z holds a
/// Fable record, ends the wait as it did before #3768.
#[test]
fn with_no_rotator_running_the_record_holds_no_change_back() {
    let f = with_profiles();
    let mut c = credit_step(&f, &fable_in_two_hours());
    let profiles = f.profiles.clone();
    let out = run_during_wait(&f, &mut c, move || {
        assert_x_has_a_credit_fable_record(&profiles);
        rotator_writes(&profiles, "Z", true, |l| fable_record_on(l, "Z"));
    });
    assert!(out.status.success(), "{}", describe(&out));
    assert_eq!(f.count("0"), 2, "the limit on X, then the retry");
    let ev = events(&out);
    assert_eq!(
        last_two(&ev),
        ["end reason=rotator capacity", "resume attempt=2"],
        "{ev:?}"
    );
}
