//! Issue #3486, outside in: a login the rotator has just read directly is
//! not read again by `amplihack profile usage`.
//!
//! Each case runs the real binary on the shared rotate fixture: a temporary
//! HOME and profile root, fake logins, and the fixture's loopback stand-in for
//! the usage endpoint, which answers each login with a canned reading and
//! counts the requests it gets. No test touches a real account, a real login
//! folder, a running rotator or the network.
//!
//! 1. A one-shot `profile rotate` reads every login directly and stores each
//!    reading. `profile usage --json` within the passive age then reports the
//!    candidate's row as `passive` and sends no request for it. The stored
//!    reading has source `direct`.
//! 2. With `AMPLIHACK_PROFILE_USAGE_PASSIVE_MAX_AGE_SECS=0`, the same
//!    `profile usage` sends its own request, as before.
//!
//! Not covered here: the rotator's line for a run of HTTP 429 answers with no
//! retry deadline, which needs a watching rotator across cycles. The unit
//! test of the run rule covers when the line is written.

#![cfg(unix)]

use crate::support::profile_rotate::{Fixture, text};
use std::fs;

const PASSIVE_ENV: &str = "AMPLIHACK_PROFILE_USAGE_PASSIVE_MAX_AGE_SECS";

/// Every login is read directly; the live login has room, so the one-shot
/// rotate stays on it.
fn fixture() -> Fixture {
    let f = Fixture::new();
    f.usage_direct("work", 10, 20);
    f.usage_direct("spare", 30, 40);
    f.usage_direct("extra", 50, 50);
    f
}

fn run(f: &Fixture, args: &[&str], passive: &str) -> std::process::Output {
    let out = f.cmd(args).env(PASSIVE_ENV, passive).output().unwrap();
    assert!(
        out.status.success(),
        "`amplihack {}` failed: {}",
        args.join(" "),
        text(&out.stderr)
    );
    out
}

fn spare_row(out: &std::process::Output) -> serde_json::Value {
    let rows: serde_json::Value = serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|e| panic!("not JSON ({e}): {}", text(&out.stdout)));
    rows.as_array()
        .unwrap()
        .iter()
        .find(|r| r["profile"] == "spare")
        .cloned()
        .unwrap_or_else(|| panic!("no spare row: {rows}"))
}

fn stored(f: &Fixture, account: &str) -> serde_json::Value {
    let raw = fs::read(f.root.join(".auto-switch.d/usage.json")).expect("usage.json");
    let file: serde_json::Value = serde_json::from_slice(&raw).unwrap();
    file["accounts"][account].clone()
}

#[test]
fn issue_3486_usage_reads_a_login_the_rotator_just_read_without_a_request() {
    let f = fixture();
    let rotated = run(&f, &["profile", "rotate"], "300");
    let rotator_reads = f.direct_usage_requests("spare");
    assert!(rotator_reads > 0, "the rotator read spare directly");
    let reading = stored(&f, "spare");
    assert_eq!(
        reading["source"],
        "direct",
        "stored reading: {reading}; rotate stdout: {}; stderr: {}",
        text(&rotated.stdout),
        text(&rotated.stderr)
    );

    let row = spare_row(&run(&f, &["profile", "usage", "--json", "spare"], "300"));
    assert_eq!(row["source"], "passive", "{row}");
    assert_eq!(row["week_all"]["used_percentage"], 40.0, "{row}");
    assert_eq!(f.direct_usage_requests("spare"), rotator_reads);
}

#[test]
fn issue_3486_with_passive_readings_off_usage_sends_its_request() {
    let f = fixture();
    run(&f, &["profile", "rotate"], "0");
    let rotator_reads = f.direct_usage_requests("spare");
    assert!(rotator_reads > 0, "the rotator read spare directly");

    let row = spare_row(&run(&f, &["profile", "usage", "--json", "spare"], "0"));
    assert_eq!(row["source"], "direct", "{row}");
    assert_eq!(f.direct_usage_requests("spare"), rotator_reads + 1);
}
