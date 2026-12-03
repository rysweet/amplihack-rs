//! Issue #3600. A primary decline whose header reset equals the time of the
//! answer, followed by a rate-limit lookup with none remaining, with a
//! stand-in clock that stops, so the lookup's reset can equal `now` at the
//! comparison. A reset that is already due reads again at once; a reset one
//! second later waits until it; a lookup with requests remaining reads again
//! at once. Results come from the stand-in calls and the reading's record.

#![cfg(target_os = "linux")]

use super::ci_wait::{
    check_reads_lookups_and_sleeps, decline_primary_check_read, fail_any_guidance_wait, goal,
    log_sleeps_with_calls, sleeps, wait,
};
use super::support::{Harness, describe};
use crate::support::exec_stub::write_executable;
use serde_json::Value;
use std::fs::{self, DirBuilder};
use std::os::unix::fs::DirBuilderExt;
use std::time::{SystemTime, UNIX_EPOCH};

/// `date +%s` prints the stopped clock in `$GH_STATE/clock`; any other call
/// goes to the system `date`.
const STAND_IN_DATE: &str = r#"#!/bin/bash
if [ "$#" -eq 1 ] && [ "$1" = +%s ] && [ -f "$GH_STATE/clock" ]; then cat "$GH_STATE/clock"; exit 0; fi
for d in /usr/bin/date /bin/date; do [ -x "$d" ] && exec "$d" "$@"; done
exit 127
"#;

/// Stops the clock that the tools and the stand-in `gh` read.
fn stop_clock(h: &Harness) {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    fs::write(h.gh.join("clock"), format!("{now}\n")).unwrap();
    write_executable(&h.bin.join("date"), STAND_IN_DATE, 0o755);
}

/// The CI wait's check read is declined once with a header reset equal to
/// the answer's time; the lookup's reset is `lookup_offset` seconds after
/// the stopped clock, with `exhausted` deciding whether it shows requests.
fn ended_window(h: &Harness, lookup_offset: u32, exhausted: bool) {
    decline_primary_check_read(h, 1, 0);
    if exhausted {
        fs::write(h.gh.join("rate-limit-exhausted"), "").unwrap();
    }
    fs::write(h.gh.join("lookup-reset"), format!("{lookup_offset}\n")).unwrap();
    stop_clock(h);
    fail_any_guidance_wait(h);
    log_sleeps_with_calls(h);
}

#[test]
fn a_lookup_reset_due_at_the_comparison_reads_again_without_a_guidance_wait() {
    let h = Harness::new();
    ended_window(&h, 0, true);
    let result = wait(&h, "");
    assert_eq!(result["outcome"], "checks-complete", "{result}");
    assert_eq!(result["checks_state"], "passed", "{result}");
    let calls = check_reads_lookups_and_sleeps(&h);
    assert!(
        calls.starts_with(&["check-runs", "rate_limit", "check-runs"]),
        "{calls:?}"
    );
    assert_eq!(calls.iter().filter(|c| **c == "rate_limit").count(), 1);
    assert!(sleeps(&h).is_empty(), "{:?}", sleeps(&h));
}

#[test]
fn a_lookup_reset_one_second_after_the_comparison_waits_until_it() {
    let h = Harness::new();
    ended_window(&h, 1, true);
    let result = wait(&h, "");
    assert_eq!(result["outcome"], "checks-complete", "{result}");
    assert_eq!(sleeps(&h), [1]);
    let calls = check_reads_lookups_and_sleeps(&h);
    assert!(
        calls.starts_with(&["check-runs", "rate_limit", "sleep", "check-runs"]),
        "{calls:?}"
    );
    assert_eq!(calls.iter().filter(|c| **c == "rate_limit").count(), 1);
}

#[test]
fn a_lookup_with_requests_remaining_at_a_stopped_clock_reads_again_once() {
    let h = Harness::new();
    ended_window(&h, 0, false);
    let result = wait(&h, "");
    assert_eq!(result["outcome"], "checks-complete", "{result}");
    let calls = check_reads_lookups_and_sleeps(&h);
    assert!(
        calls.starts_with(&["check-runs", "rate_limit", "check-runs"]),
        "{calls:?}"
    );
    assert_eq!(calls.iter().filter(|c| **c == "rate_limit").count(), 1);
    assert!(sleeps(&h).is_empty(), "{:?}", sleeps(&h));
}

/// Logs each `recipe guidance wait` in the call log and fails it, so a
/// reading that entered the guidance wait ends with an error instead of
/// blocking (with `fail_any_guidance_wait`, the fallback wait fails too);
/// anything else goes to the real binary.
const FAILING_GUIDANCE_WAIT: &str = r#"#!/bin/bash
if [ "${1:-} ${2:-} ${3:-}" = "recipe guidance wait" ]; then
  printf 'guidance wait\n' >> "$GH_STATE/calls.log"
  exit 1
fi
exec "$REAL_AMPLIHACK" "$@"
"#;

#[test]
fn a_reading_whose_lookup_reset_is_due_reads_the_repository_again() {
    let h = Harness::new();
    let turn = h.state.join("turns/001");
    DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(&turn)
        .unwrap();
    fs::write(h.gh.join("decline-core-repo"), "1\n").unwrap();
    fs::write(h.gh.join("primary-reset"), "0\n").unwrap();
    fs::write(h.gh.join("rate-limit-exhausted"), "").unwrap();
    fs::write(h.gh.join("lookup-reset"), "0\n").unwrap();
    stop_clock(&h);
    fail_any_guidance_wait(&h);
    log_sleeps_with_calls(&h);
    let wrapper = h.base.join("guidance-wait-fails");
    write_executable(&wrapper, FAILING_GUIDANCE_WAIT, 0o755);
    let out = goal(&h, &["read"])
        .env("AMPLIHACK_BIN", &wrapper)
        .env("REAL_AMPLIHACK", h.bin.join("amplihack"))
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", describe(&out));
    let reading: Value =
        serde_json::from_slice(&fs::read(turn.join("goal.json")).unwrap()).unwrap();
    assert_eq!(reading["repository"]["error"], Value::Null, "{reading}");
    let calls = h.calls();
    let repository_reads = calls
        .iter()
        .filter(|c| c.split_whitespace().any(|w| w == "repos/o/r"))
        .count();
    assert_eq!(repository_reads, 2, "{calls:?}");
    assert!(!calls.iter().any(|c| c == "guidance wait"), "{calls:?}");
    assert_eq!(calls.iter().filter(|c| *c == "api rate_limit").count(), 1);
    assert!(sleeps(&h).is_empty(), "{:?}", sleeps(&h));
}
