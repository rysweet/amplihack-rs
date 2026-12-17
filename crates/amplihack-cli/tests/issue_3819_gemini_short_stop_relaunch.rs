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

use crate::issue_3819_real_runner_gemini_step::{describe, recorded, run_recipe_on_gemini};

/// A fake Gemini CLI: records each launch, writes `$AMPLIHACK_3819_STOP` as
/// its stop report on the first and answers on every later one.
const FAKE_GEMINI: &str = r#"#!/bin/sh
case "$1" in --version) echo 0.74.0; exit 0 ;; esac
rec="$AMPLIHACK_3819_REC"
printf '%s\n' "$@" > "$rec/argv.$$.$(date +%s%N)"
cat > /dev/null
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
    let (_tmp, rec, output) = run_recipe_on_gemini(
        FAKE_GEMINI,
        &[
            ("AMPLIHACK_3819_STOP", stop),
            ("AMPLIHACK_RATELIMIT_BASE_DELAY_SECS", "0"),
        ],
    );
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
/// and started again, not ended as a usage limit.
#[test]
fn a_short_stated_reset_is_waited_out_and_started_again() {
    let stop = report(
        "RetryableQuotaError",
        "You exceeded your current quota, please check your plan and billing details. \
         Please retry in 1.5s.",
    );
    let started = std::time::Instant::now();
    let (launches, output, shown) = run(&stop);
    assert!(output.status.success(), "the run must succeed:\n{shown}");
    assert_eq!(launches, 2, "one stop, one relaunch:\n{shown}");
    assert!(
        started.elapsed() >= std::time::Duration::from_secs(2),
        "the stated reset is waited for, rounded up to whole seconds"
    );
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
