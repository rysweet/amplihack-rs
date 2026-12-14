//! Issue #3392: a login shared by two hosts runs out before either host's
//! rotator moves.
//!
//! 1. The rotator reads its live login's figure fresh in every cycle. Two
//!    hosts on one login are simulated by a stored `usage.json` reading of
//!    the live login at low use (this host's last figure) while the usage
//!    stand-in answers that login near its limit (the other host's use). One
//!    `profile rotate` sends a request for the live login and moves to the
//!    candidate with room.
//! 2. A usage-limit stop on the live login, handed over through the hidden
//!    `profile note-limit` command (which the `limit-resume` hook runs),
//!    makes a rotator waiting an hour between cycles move at once, and the
//!    rotate ledger holds the block.
//! 3. The command judges only the last non-empty line of the stop text, as
//!    the step reader judges a model's output; a stop on one model's limit
//!    records that model for the login and writes no block, as a step's
//!    does (issue #3537); a block that already stands leaves a line in the
//!    rotate log too; the stop text never reaches the rotate log.
//! 4. The command is run exactly as the hook runs it: the argv and the root
//!    variable come from `amplihack_utils::rotator_status`, the contract the
//!    hook's spawn is pinned to by its own tests (`limit_note.rs` in
//!    `amplihack-hooks`). The hook does not wait for the command, so the
//!    command records its own outcome: a stop text with no limit message, a
//!    login that is not a profile name and an input that cannot be read
//!    each record nothing and add one line to the rotate log, and a root
//!    with no ledger records nothing and writes no rotate log (issue #3663).
//!    Each says so by its exit status too.
//!
//! Each case runs the real binary on the shared rotate fixture: a temporary
//! HOME and profile root, fake logins and the loopback usage stand-in. No
//! sleeps: `wait_until` only.

#![cfg(target_os = "linux")]

use crate::support::fake_proc::FakeProc;
use crate::support::profile_rotate::*;
use crate::support::wait::{output_within, wait_until};
use amplihack_utils::rotator_status::ROOT_ENV;
use amplihack_utils::rotator_status::note_limit::{
    NOTE_LIMIT_ARGS, NOTE_LIMIT_NO_LEDGER, NOTE_LIMIT_UNRECOGNISED,
};
use std::fs;
use std::io::Write;
use std::process::Stdio;

const PASSIVE_ENV: &str = "AMPLIHACK_PROFILE_USAGE_PASSIVE_MAX_AGE_SECS";

#[test]
fn issue_3392_the_rotator_reads_the_live_login_fresh_not_its_stored_figure() {
    let f = Fixture::new();
    // The other host has used the login almost to its limit.
    f.usage_direct("work", 99, 40);
    f.usage_direct("spare", 10, 20);
    f.usage_direct("extra", 50, 50);
    // This host's own last figure, stored a moment ago, is low.
    f.passive(&[("work", 20, 40)]);
    let out = f
        .cmd(&["profile", "rotate"])
        .env(PASSIVE_ENV, "300")
        .output()
        .unwrap();
    assert_no_secrets(&out);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert!(
        f.direct_usage_requests("work") >= 1,
        "the live login was read from the usage endpoint"
    );
    assert_eq!(
        f.home_account(),
        "uuid-spare",
        "moved to the login with room"
    );
}

/// Starts a rotator that waits an hour between cycles.
fn start_hourly(f: &Fixture) -> FakeProc {
    let proc = FakeProc::new();
    f.with_proc(&proc);
    let out = output_within(
        "`profile rotate start --interval 3600`",
        &mut f.cmd(&[
            "profile",
            "rotate",
            "start",
            "--interval",
            "3600",
            "--hold",
            "0",
        ]),
    );
    assert!(out.status.success(), "{}", text(&out.stderr));
    let pid: u32 = fs::read_to_string(f.rotate_dir().join("rotate.pid"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    proc.link_own(pid);
    proc
}

/// Runs `note-limit` as the hook does: the shared argv, the login, the
/// profile root in the shared variable, and `stop` on standard input.
fn note_limit(f: &Fixture, login: &str, stop: &str) -> std::process::Output {
    let mut child = note_limit_cmd(f, login)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stop.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

/// The command as the hook starts it, before its standard streams are set.
fn note_limit_cmd(f: &Fixture, login: &str) -> std::process::Command {
    let mut args: Vec<&str> = NOTE_LIMIT_ARGS.to_vec();
    args.push(login);
    let mut cmd = f.cmd_no_root_env(&args);
    cmd.env(ROOT_ENV, &f.root);
    cmd
}

/// The stop text Claude Code shows for a session limit, with a reset two
/// hours from now in UTC.
fn session_stop() -> String {
    limit_stop("session")
}

/// The stop text Claude Code shows for the limit `what`, with a reset two
/// hours from now in UTC.
fn limit_stop(what: &str) -> String {
    let at = chrono::Utc::now() + chrono::Duration::hours(2);
    format!(
        "You've hit your {what} limit · resets {} (UTC)",
        at.format("%-I:%M%P")
    )
}

/// A fixture with a rotate ledger, written by one cycle, and the rotate
/// log's line count after it.
fn after_one_cycle() -> (Fixture, usize) {
    let f = Fixture::new();
    f.usage_direct("work", 10, 10);
    f.usage_direct("spare", 10, 20);
    f.usage_direct("extra", 50, 50);
    let out = f.cmd(&["profile", "rotate"]).output().unwrap();
    assert!(out.status.success(), "{}", text(&out.stderr));
    let lines = f.log().lines().count();
    (f, lines)
}

fn blocks(f: &Fixture) -> serde_json::Value {
    f.ledger().expect("the rotate ledger")["overflow_blocked"].clone()
}

#[test]
fn issue_3392_a_limit_stop_handed_over_moves_a_waiting_rotator_at_once() {
    let f = Fixture::new();
    f.usage_direct("work", 10, 10);
    f.usage_direct("spare", 10, 20);
    f.usage_direct("extra", 50, 50);
    let _proc = start_hourly(&f);
    // The cycle line is logged before the cycle saves the ledger, and the
    // hand-off needs the ledger, so wait for both.
    wait_until("the first cycle and its ledger", || {
        f.log().lines().any(|l| l.contains(" cycle live=work")) && f.ledger().is_some()
    });
    // Another host spends the live login between cycles and a session here
    // stops on it. With an hourly interval nothing else starts a cycle, so
    // a swap shows that the hand-off did; the cycle it starts reads the
    // login at its limit, whichever second the block was written in.
    f.usage_direct("work", 100, 10);
    let out = note_limit(&f, "work", &session_stop());
    assert!(out.status.success(), "{}", text(&out.stderr));
    wait_until("a swap off work after the stop", || {
        f.log()
            .lines()
            .any(|l| l.contains(" swap ") && l.contains("work->"))
    });
    let ledger = f.ledger().expect("the rotate ledger");
    assert!(
        ledger["overflow_blocked"]["work"].is_object(),
        "the ledger holds the block: {ledger}"
    );
}

#[test]
fn issue_3392_a_stop_with_no_limit_message_records_nothing_and_says_so() {
    let f = Fixture::new();
    f.usage_direct("work", 10, 10);
    f.usage_direct("spare", 10, 20);
    f.usage_direct("extra", 50, 50);
    // One cycle writes the ledger, so only the text decides.
    let out = f.cmd(&["profile", "rotate"]).output().unwrap();
    assert!(out.status.success(), "{}", text(&out.stderr));
    let before = f.ledger().expect("the rotate ledger");
    let log_before = f.log().lines().count();
    let out = note_limit(&f, "work", "Something else went wrong");
    assert_eq!(
        out.status.code(),
        Some(NOTE_LIMIT_UNRECOGNISED),
        "{}",
        text(&out.stderr)
    );
    let after = f.ledger().expect("the rotate ledger");
    assert_eq!(
        before["overflow_blocked"], after["overflow_blocked"],
        "no block is written"
    );
    assert_eq!(
        f.log().lines().count(),
        log_before + 1,
        "the command logs its own outcome in the rotate log"
    );
}

#[test]
fn issue_3392_a_root_with_no_ledger_records_nothing_and_says_so() {
    let f = Fixture::new();
    assert!(f.ledger().is_none(), "the fixture starts with no ledger");
    let out = note_limit(&f, "work", &session_stop());
    assert_eq!(
        out.status.code(),
        Some(NOTE_LIMIT_NO_LEDGER),
        "{}",
        text(&out.stderr)
    );
    assert!(f.ledger().is_none(), "no ledger is created");
    assert!(
        !f.rotate_dir().join("rotate.log").exists(),
        "no rotate log is created"
    );
}

#[test]
fn issue_3392_a_stop_on_one_models_limit_writes_no_block() {
    let (f, _) = after_one_cycle();
    let before = blocks(&f);
    let out = note_limit(&f, "work", &limit_stop("Opus"));
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(blocks(&f), before, "no block is written for the login");
    assert!(blocks(&f).get("work").is_none());
    let ledger = f.ledger().expect("the rotate ledger");
    let models = &ledger["model_limits"];
    assert!(
        models["work"]["Opus"].is_object(),
        "the limit is recorded for the login and model: {ledger}"
    );
    assert_eq!(models.as_object().map(|m| m.len()), Some(1), "{ledger}");
    assert_eq!(models["work"].as_object().map(|m| m.len()), Some(1));
}

#[test]
fn issue_3392_only_the_last_line_of_the_stop_text_is_judged() {
    let (f, lines) = after_one_cycle();
    let before = blocks(&f);
    // The model quotes a limit line, then goes on.
    let stop = format!("{}\nThat is the message you saw.", session_stop());
    let out = note_limit(&f, "work", &stop);
    assert_eq!(out.status.code(), Some(NOTE_LIMIT_UNRECOGNISED));
    assert_eq!(blocks(&f), before, "no block is written");
    assert_eq!(f.log().lines().count(), lines + 1);
    // The same line last is a limit.
    let stop = format!("That is the message you saw.\n{}\n", session_stop());
    let out = note_limit(&f, "work", &stop);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert!(blocks(&f)["work"].is_object(), "{}", blocks(&f));
}

#[test]
fn issue_3392_the_stop_text_never_reaches_the_rotate_log() {
    let (f, _) = after_one_cycle();
    let marker = "q7-marker-of-this-stop";
    for stop in [
        format!("{marker}\n{}", session_stop()),
        format!("{}\n{marker}", session_stop()),
    ] {
        note_limit(&f, "work", &stop);
    }
    let log = f.log();
    assert!(!log.contains(marker), "{log}");
    assert!(!log.contains("hit your"), "{log}");
}

#[test]
fn issue_3392_a_block_that_already_stands_is_logged_too() {
    let (f, _) = after_one_cycle();
    let out = note_limit(&f, "work", &session_stop());
    assert!(out.status.success(), "{}", text(&out.stderr));
    let block = blocks(&f)["work"].clone();
    assert!(block.is_object(), "{}", blocks(&f));
    let lines = f.log().lines().count();
    let out = note_limit(&f, "work", &session_stop());
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(blocks(&f)["work"], block, "the block is not extended");
    assert_eq!(f.log().lines().count(), lines + 1, "one line in the log");
}

#[test]
fn issue_3392_a_login_that_is_not_a_profile_name_records_nothing_and_says_so() {
    let (f, lines) = after_one_cycle();
    let before = blocks(&f);
    let out = note_limit(&f, "../work", &session_stop());
    assert!(!out.status.success());
    assert_eq!(blocks(&f), before, "no block is written");
    assert_eq!(f.log().lines().count(), lines + 1);
}

#[test]
fn issue_3392_an_input_that_cannot_be_read_records_nothing_and_says_so() {
    let (f, lines) = after_one_cycle();
    let before = blocks(&f);
    // A directory opens, but reading it fails.
    let dir = fs::File::open(f.rotate_dir()).unwrap();
    let out = note_limit_cmd(&f, "work")
        .stdin(Stdio::from(dir))
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert_eq!(blocks(&f), before, "no block is written");
    assert_eq!(f.log().lines().count(), lines + 1);
}
