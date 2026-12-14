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
//! 3. The command is run exactly as the hook runs it: the argv and the root
//!    variable come from `amplihack_utils::rotator_status`, the contract the
//!    hook's spawn is pinned to by its own tests (`limit_note.rs` in
//!    `amplihack-hooks`). The hook does not wait for the command, so the
//!    command records its own outcome: a stop text with no limit message
//!    records nothing and adds one line to the rotate log, and a root with
//!    no ledger records nothing and writes no rotate log (issue #3663). Each
//!    says so by its exit status too.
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
    let mut args: Vec<&str> = NOTE_LIMIT_ARGS.to_vec();
    args.push(login);
    let mut child = f
        .cmd_no_root_env(&args)
        .env(ROOT_ENV, &f.root)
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

/// The stop text Claude Code shows for a session limit, with a reset two
/// hours from now in UTC.
fn session_stop() -> String {
    let at = chrono::Utc::now() + chrono::Duration::hours(2);
    format!(
        "You've hit your session limit · resets {} (UTC)",
        at.format("%-I:%M%P")
    )
}

#[test]
fn issue_3392_a_limit_stop_handed_over_moves_a_waiting_rotator_at_once() {
    let f = Fixture::new();
    f.usage_direct("work", 10, 10);
    f.usage_direct("spare", 10, 20);
    f.usage_direct("extra", 50, 50);
    let _proc = start_hourly(&f);
    wait_until("the first cycle", || {
        f.log().lines().any(|l| l.contains(" cycle live=work"))
    });
    // A session stops on the live login between cycles. The usage
    // stand-in still answers it with room, so only the recorded block
    // can move the rotator before its hourly cycle.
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
