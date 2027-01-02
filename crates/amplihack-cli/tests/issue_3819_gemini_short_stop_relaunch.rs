//! Issue #3819: a Gemini run turns the recipe runner's rate-limit retry off,
//! and `amplihack gemini` starts Gemini again itself after a stop that is
//! short-lived. A stop that lifts in hours is not repeated.
//!
//! Each test runs one agent step through the runner built at the revision in
//! `claude-plugin/recipe-runner.rev`, with a fake Gemini CLI whose first
//! launch writes a stop report the way Gemini CLI 0.74.0 does under
//! `-o json` (bare pretty-printed JSON on stderr, see
//! `src/commands/launch/fixtures/gemini-json-output-0.74.0.ts.txt`) and exits
//! with Gemini's code for it, and whose later launches answer.
//! `AMPLIHACK_RATELIMIT_BASE_DELAY_SECS=0` keeps the backoff out of the test;
//! a stated reset is still waited for.

#![cfg(unix)]

use crate::issue_3819_real_runner_gemini_step::{
    describe, recorded, run_recipe_on_gemini, run_recipe_on_gemini_with_stdin,
};
use std::io::Write;
use std::process::Stdio;

/// A fake Gemini CLI: records each launch and what it read on stdin, writes
/// `$AMPLIHACK_3819_STOP` as its stop report on the first and answers on
/// every later one, or exits 1 there with `$AMPLIHACK_3819_THEN_FAIL` set.
const FAKE_GEMINI: &str = r#"#!/bin/sh
case "$1" in --version) echo 0.74.0; exit 0 ;; esac
rec="$AMPLIHACK_3819_REC"
n="$$.$(date +%s%N)"
printf '%s\n' "$@" > "$rec/argv.$n"
cat > "$rec/stdin.$n"
if [ -e "$rec/stopped" ] && [ -n "$AMPLIHACK_3819_THEN_FAIL" ]; then
  exit 1
fi
if [ ! -e "$rec/stopped" ]; then
  : > "$rec/stopped"
  printf '%s\n' "$AMPLIHACK_3819_STOP" >&2
  exit 173
fi
cat <<'JSON'
{"session_id":"s-3819","response":"done","stats":{"models":{"gemini-2.5-pro":{"tokens":{"input":1,"candidates":1,"total":2}}}}}
JSON
exit 0
"#;

/// Gemini's stop report for `error_type` and `message`, as its
/// `JsonFormatter.formatError` writes it.
fn report(error_type: &str, message: &str) -> String {
    let error = serde_json::json!({
        "session_id": "s-3819",
        "error": {"type": error_type, "message": message, "code": 429},
    });
    serde_json::to_string_pretty(&error).unwrap()
}

/// The step's launches, and the run's output, for a first launch that stops
/// on `stop`.
fn run(stop: &str) -> (usize, std::process::Output, String) {
    run_with(stop, &[])
}

/// [`run`] with `env` set over the run's own.
fn run_with(stop: &str, env: &[(&str, &str)]) -> (usize, std::process::Output, String) {
    let mut vars = vec![
        ("AMPLIHACK_3819_STOP", stop),
        ("AMPLIHACK_RATELIMIT_BASE_DELAY_SECS", "0"),
    ];
    vars.extend_from_slice(env);
    let (_tmp, rec, output) = run_recipe_on_gemini(FAKE_GEMINI, &vars);
    let shown = describe(&output, &rec);
    (recorded(&rec, "argv.").len(), output, shown)
}

/// A server capacity shortage that states no reset: before, the runner's
/// retry was the only one it had; now `amplihack gemini` starts Gemini again.
#[test]
fn a_capacity_shortage_is_started_again_and_the_step_succeeds() {
    let stop = report(
        "TerminalQuotaError",
        "No capacity available for model gemini-2.5-pro: MODEL_CAPACITY_EXHAUSTED",
    );
    let (launches, output, shown) = run(&stop);
    assert!(output.status.success(), "the run must succeed:\n{shown}");
    // The runner keeps no stderr of a step that succeeds, so the launches
    // the fake recorded are the evidence of the relaunch.
    assert_eq!(launches, 2, "one stop, one relaunch:\n{shown}");
}

/// A per-minute 429 whose message states a reset of seconds is waited out
/// and started again, not ended as a usage limit. The second launch fails so
/// that the step's output, which the runner keeps only for a failure, shows
/// the wait that was asked for. With no backoff, only the stated reset can
/// ask for one: 1.5s is 2s rounded up, or 1s once a second has turned.
#[test]
fn a_short_stated_reset_is_waited_out_and_started_again() {
    let stop = report(
        "RetryableQuotaError",
        "You exceeded your current quota, please check your plan and billing details. \
         Please retry in 1.5s.",
    );
    let (launches, _output, shown) = run_with(
        &stop,
        &[
            ("AMPLIHACK_USAGE_LIMIT_WAIT", "1"),
            ("AMPLIHACK_3819_THEN_FAIL", "1"),
        ],
    );
    assert_eq!(launches, 2, "one stop, one relaunch:\n{shown}");
    assert!(
        ["1s", "2s"]
            .iter()
            .any(|wait| shown.contains(&format!("starting Gemini again in {wait}"))),
        "the stated reset is asked to be waited for:\n{shown}"
    );
}

/// Issue #4218: with the usage wait off, a usage limit ends the step at once,
/// however soon its reset.
#[test]
fn with_the_usage_wait_off_a_usage_limit_is_not_waited_out() {
    let stop = report(
        "RetryableQuotaError",
        "You exceeded your current quota, please check your plan and billing details. \
         Please retry in 1.5s.",
    );
    let (launches, output, shown) = run(&stop);
    assert!(!output.status.success(), "the run must fail:\n{shown}");
    assert_eq!(launches, 1, "no relaunch:\n{shown}");
    assert!(shown.contains("Gemini usage limit (session)"), "{shown}");
}

/// A quota stop that lifts in an hour is not repeated by either layer: the
/// step fails at once and the verdict is the usage limit with its reset.
#[test]
fn a_one_hour_quota_stop_is_not_started_again() {
    let stop = report(
        "TerminalQuotaError",
        "Resource has been exhausted (e.g. check quota).\nSuggested retry after 3600s.",
    );
    let (launches, output, shown) = run(&stop);
    assert!(!output.status.success(), "the run must fail:\n{shown}");
    assert_eq!(
        launches, 1,
        "no relaunch by the runner or amplihack:\n{shown}"
    );
    assert!(shown.contains("usage_limit"), "{shown}");
    assert!(shown.contains("Gemini usage limit (session)"), "{shown}");
}

/// The operator's own count is the runner's to use, and `amplihack gemini`
/// does not add a second layer of retries on top of it.
#[test]
fn an_operators_zero_turns_every_retry_off() {
    let stop = report(
        "TerminalQuotaError",
        "No capacity available for model gemini-2.5-pro: MODEL_CAPACITY_EXHAUSTED",
    );
    let (_tmp, rec, output) = run_recipe_on_gemini(
        FAKE_GEMINI,
        &[
            ("AMPLIHACK_3819_STOP", stop.as_str()),
            ("AMPLIHACK_RATELIMIT_MAX_RETRIES", "0"),
        ],
    );
    let shown = describe(&output, &rec);
    assert!(!output.status.success(), "the run must fail:\n{shown}");
    assert_eq!(recorded(&rec, "argv.").len(), 1, "{shown}");
}

pub(crate) fn capacity_shortage() -> String {
    report(
        "TerminalQuotaError",
        "No capacity available for model gemini-2.5-pro: MODEL_CAPACITY_EXHAUSTED",
    )
}

/// The recipe-runner pin pipes stdin only to `claude`, `launch` and
/// RustyClawd steps, so a `gemini` step inherits the stdin of
/// `amplihack recipe run`. Started from a pipe that stays open and carries
/// nothing (a wrapper script, an agent's tool call), the step is still
/// started again, and Gemini is given no stdin rather than the open pipe.
#[test]
fn a_silent_open_pipe_on_stdin_does_not_stop_the_relaunch() {
    let stop = capacity_shortage();
    let (reader, writer) = std::io::pipe().unwrap();
    let (_tmp, rec, output) = run_recipe_on_gemini_with_stdin(
        FAKE_GEMINI,
        &[
            ("AMPLIHACK_3819_STOP", stop.as_str()),
            ("AMPLIHACK_RATELIMIT_BASE_DELAY_SECS", "0"),
        ],
        Stdio::from(reader),
    );
    // Held open until the run has ended: nothing is written and no end
    // arrives while it runs.
    drop(writer);
    let shown = describe(&output, &rec);
    assert!(output.status.success(), "the run must succeed:\n{shown}");
    assert_eq!(
        recorded(&rec, "argv.").len(),
        2,
        "one stop, one relaunch:\n{shown}"
    );
    assert!(
        recorded(&rec, "stdin.").iter().all(String::is_empty),
        "no launch read anything:\n{shown}"
    );
}

/// Input piped to the run is not the step's: the runner never gives a
/// `gemini` step stdin, so without the operator's opt-in every launch gets
/// none, decided at once rather than by a timer.
#[test]
fn input_piped_to_the_run_reaches_no_launch_without_the_opt_in() {
    let stop = capacity_shortage();
    let (reader, mut writer) = std::io::pipe().unwrap();
    writer.write_all(b"PIPED3819 extra context\n").unwrap();
    drop(writer);
    let (_tmp, rec, output) = run_recipe_on_gemini_with_stdin(
        FAKE_GEMINI,
        &[
            ("AMPLIHACK_3819_STOP", stop.as_str()),
            ("AMPLIHACK_RATELIMIT_BASE_DELAY_SECS", "0"),
        ],
        Stdio::from(reader),
    );
    let shown = describe(&output, &rec);
    assert!(output.status.success(), "the run must succeed:\n{shown}");
    let stdins = recorded(&rec, "stdin.");
    assert_eq!(stdins.len(), 2, "one stop, one relaunch:\n{shown}");
    assert!(stdins.iter().all(String::is_empty), "{shown}");
}

/// With `AMPLIHACK_GEMINI_STEP_STDIN=read`, input piped to the run reaches
/// every launch of the step whole.
#[test]
fn opted_in_piped_input_reaches_the_relaunch_too() {
    let stop = capacity_shortage();
    let (reader, mut writer) = std::io::pipe().unwrap();
    writer.write_all(b"PIPED3819 extra context\n").unwrap();
    drop(writer);
    let (_tmp, rec, output) = run_recipe_on_gemini_with_stdin(
        FAKE_GEMINI,
        &[
            ("AMPLIHACK_3819_STOP", stop.as_str()),
            ("AMPLIHACK_RATELIMIT_BASE_DELAY_SECS", "0"),
            ("AMPLIHACK_GEMINI_STEP_STDIN", "read"),
        ],
        Stdio::from(reader),
    );
    let shown = describe(&output, &rec);
    assert!(output.status.success(), "the run must succeed:\n{shown}");
    let stdins = recorded(&rec, "stdin.");
    assert_eq!(stdins.len(), 2, "one stop, one relaunch:\n{shown}");
    for read in &stdins {
        assert_eq!(read, "PIPED3819 extra context\n", "{shown}");
    }
}

/// A non-empty file redirected to the run's stdin is reopened from its start
/// for every launch, not read into memory and not used up by the first.
#[test]
fn a_file_on_stdin_reaches_every_launch() {
    let stop = capacity_shortage();
    let mut file = tempfile::tempfile().unwrap();
    file.write_all(b"FILE3819 context\n").unwrap();
    std::io::Seek::rewind(&mut file).unwrap();
    let (_tmp, rec, output) = run_recipe_on_gemini_with_stdin(
        FAKE_GEMINI,
        &[
            ("AMPLIHACK_3819_STOP", stop.as_str()),
            ("AMPLIHACK_RATELIMIT_BASE_DELAY_SECS", "0"),
        ],
        Stdio::from(file),
    );
    let shown = describe(&output, &rec);
    assert!(output.status.success(), "the run must succeed:\n{shown}");
    let stdins = recorded(&rec, "stdin.");
    assert_eq!(stdins.len(), 2, "one stop, one relaunch:\n{shown}");
    for read in &stdins {
        assert_eq!(read, "FILE3819 context\n", "{shown}");
    }
}
