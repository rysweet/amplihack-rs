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
//!
//! Each case runs the real binary on the shared rotate fixture: a temporary
//! HOME and profile root, fake logins and the loopback usage stand-in. No
//! sleeps: `wait_until` only.

#![cfg(target_os = "linux")]

use crate::support::fake_proc::FakeProc;
use crate::support::profile_rotate::*;
use crate::support::wait::{output_within, wait_until};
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
    // The login runs out between cycles, and a session stops on it.
    f.usage_direct("work", 100, 40);
    let mut child = f
        .cmd(&["profile", "note-limit", "work"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(session_stop().as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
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
