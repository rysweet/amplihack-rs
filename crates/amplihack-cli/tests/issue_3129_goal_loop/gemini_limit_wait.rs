//! Issue #3819, point 5: a goal loop on Gemini whose turns stop on a quota
//! waits for the reset the stop stated, then starts its next turn.
//!
//! The run is the real binary, the pinned runner and the real recipes, with
//! the stand-in gh of `support` and a stand-in `gemini` on PATH, started by
//! the real `amplihack gemini`. The first two turns' agents print Gemini's
//! own JSON quota report, brought to a reset a few seconds away, and fail.
//! No guidance is sent and no login changes, so only the reset can end the
//! wait. The result is the event the wait printed, the turns' records and
//! the merge, never a message's wording.

#![cfg(target_os = "linux")]

use super::support::{Harness, MERGE_WHEN_GREEN, STUB_AGENT, describe};
use crate::support::exec_stub::write_executable;
use crate::support::wait::{self, CEILING};
use serde_json::{Value, json};
use std::fs;
use std::process::{Output, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

/// How far away the stop's reset is. Nothing depends on the wait starting
/// before it: a reset that has passed by then ends the wait too.
const RESET_SECS: i64 = 3;

/// A quota stop as Gemini CLI 0.74.0 writes it to stderr under `-o json`,
/// built from its released source (`gemini-json-output-0.74.0.ts.txt` beside
/// it).
const GEMINI_QUOTA_STOP: &str =
    include_str!("../../src/commands/launch/fixtures/gemini-quota-stop-0.74.0.stderr");

/// Gemini CLI around the stub agent: its answer becomes the JSON result.
const FAKE_GEMINI: &str = r#"#!/usr/bin/env bash
if [ "${1:-}" = "--version" ]; then echo 0.74.0; exit 0; fi
answer="$(bash "$STUB_LOG/gemini-agent.sh" "$@")"; rc=$?
[ "$rc" -eq 0 ] || exit "$rc"
jq -cn --arg r "$answer" '{session_id:"s", response:$r, stats:{models:{}}}'
"#;

fn now() -> i64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    i64::try_from(since.as_secs()).unwrap()
}

#[test]
fn a_gemini_quota_stop_waits_for_its_stated_reset_then_the_next_turn_starts() {
    let h = Harness::new();
    write_executable(&h.bin.join("gemini"), FAKE_GEMINI, 0o755);
    fs::write(h.base.join("gemini-agent.sh"), STUB_AGENT).unwrap();
    // Gemini CLI 0.74.0's own stop report, with its reset brought near.
    let report =
        GEMINI_QUOTA_STOP.replace("retry after 3600s.", &format!("retry after {RESET_SECS}s."));
    assert_ne!(
        report, GEMINI_QUOTA_STOP,
        "the fixture states a 3600s reset"
    );
    h.policy(&format!(
        r#"
case "${{TURN##*/}}" in
  001|002)
    cat >&2 <<'REPORT'
{report}REPORT
    exit 1 ;;
esac
{MERGE_WHEN_GREEN}
"#
    ));
    let stdout_path = h.base.join("drive.stdout");
    let stderr_path = h.base.join("drive.stderr");
    let mut c = h.drive_command("auto-drive-to-merge", &["no_merge=false"]);
    // The reset is seconds away, which makes the stop short-lived, and
    // `amplihack gemini` would start Gemini again within the turn. The
    // operator's zero keeps every stop to one launch, so the turns fail and
    // the goal loop's wait is what this test sees.
    c.env("AMPLIHACK_AGENT_BINARY", "gemini")
        .env("AMPLIHACK_RATELIMIT_MAX_RETRIES", "0")
        .env_remove("AMPLIHACK_CLAUDE_BINARY_PATH")
        .env_remove("GEMINI_CLI_HOME")
        .env_remove("AMPLIHACK_GEMINI_USER_HOME")
        .env_remove("GEMINI_SANDBOX")
        .stdout(Stdio::from(fs::File::create(&stdout_path).unwrap()))
        .stderr(Stdio::from(fs::File::create(&stderr_path).unwrap()));
    let started = now();
    // A wait that nothing ends, as before #3819 when the loop did not know
    // the harness and waited for guidance alone, fails at the ceiling.
    let mut child = wait::spawn_once("the goal loop", &mut c);
    let status = wait::wait_child_with_ceiling("the goal loop", &mut child, CEILING);
    let out = Output {
        status,
        stdout: fs::read(&stdout_path).unwrap(),
        stderr: fs::read(&stderr_path).unwrap(),
    };

    assert_eq!(
        h.loop_end()["end"],
        json!("merged"),
        "{}\n{}",
        h.loop_end(),
        describe(&out)
    );
    assert_eq!(h.turns(), vec!["001", "002", "003"], "{}", describe(&out));
    let first = h.result("001");
    assert_eq!(first["recovery"], json!("next-turn"), "{first}");
    let second = h.result("002");
    assert_eq!(second["recovery"], json!("usage-limit-wait"), "{second}");
    assert_eq!(second["failure"]["class"], json!("usage_limit"), "{second}");
    let reset = second["failure"]["limit_resets_at"]
        .as_i64()
        .unwrap_or_else(|| panic!("the turn's record has the stated reset: {second}"));
    assert!(
        reset >= started + RESET_SECS && reset <= now(),
        "the reset counts from the stop, and the run went on after it: {reset}"
    );

    // Which event ended the wait: the event command's own, and no guidance.
    let turn = h.state.join("turns/002");
    let wait = fs::read_to_string(turn.join("class-wait.json")).unwrap_or_default();
    let ended: Vec<Value> = wait
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    assert_eq!(
        ended,
        [json!({"event": "command", "exit": 0})],
        "one wait, ended by the limit wait\n{wait}"
    );
    let log = fs::read_to_string(turn.join("class-wait.err")).unwrap_or_default();
    let events: Vec<Value> = log
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|v| v.get("event").is_some())
        .collect();
    assert_eq!(events, [json!({"event": "limit-reset"})], "{log}");
    assert_eq!(h.merge_calls().len(), 1, "{:?}", h.calls());
}
