//! Issue #3819: a headless Gemini launch's JSON result becomes the step's
//! answer, a usage line and, for a quota stop, a limit line.

use std::time::{Duration, Instant};

use super::gemini_output::{
    GeminiResult, NoUsage, USAGE_FILE, USAGE_LOCK_WAIT, Usage, append_usage,
    limit_line_from_stderr, no_usage_warning, parse_result, record_usage,
};
use super::gemini_pipes::{Reader, Stdout};
use super::model_tiers::record::Skipped;
use crate::commands::recipe::run::limit_patterns::{LimitKind, limit_message};

/// The shape Gemini CLI 0.74.0's `JsonFormatter` writes, trimmed.
const RESULT: &str = r#"{
  "session_id": "s-1",
  "response": "The answer.",
  "stats": {
    "models": {
      "gemini-2.5-pro": {
        "api": {"totalRequests": 2, "totalErrors": 0, "totalLatencyMs": 900},
        "tokens": {"input": 100, "prompt": 140, "candidates": 30, "total": 200, "cached": 40, "thoughts": 25, "tool": 5}
      },
      "gemini-3.1-flash-lite": {
        "tokens": {"input": 10, "prompt": 10, "candidates": 2, "total": 12, "cached": 0, "thoughts": 0, "tool": 0}
      }
    },
    "tools": {},
    "files": {}
  }
}"#;

fn error_report(error_type: &str, message: &str) -> String {
    format!(
        "[ERROR] {{\n  \"session_id\": \"s-1\",\n  \"error\": {{\n    \"type\": \"{error_type}\",\n    \
         \"message\": \"{message}\",\n    \"code\": 1\n  }}\n}}\n"
    )
}

#[test]
fn the_result_gives_the_response_and_summed_counts() {
    let GeminiResult::Json { response, usage } = parse_result(RESULT.as_bytes()) else {
        panic!("Gemini's JSON result");
    };
    assert_eq!(response.as_deref(), Some("The answer."));
    let usage = usage.expect("counts");
    assert_eq!(usage.models, ["gemini-2.5-pro", "gemini-3.1-flash-lite"]);
    assert_eq!(usage.input_tokens, 110);
    assert_eq!(usage.output_tokens, 32);
    assert_eq!(usage.cached_tokens, 40);
    assert_eq!(usage.thoughts_tokens, 25);
    assert_eq!(usage.tool_tokens, 5);
    assert_eq!(usage.total_tokens, 212);
}

#[test]
fn output_that_is_not_geminis_json_is_passed_on() {
    for raw in ["plain text answer\n", "", "[1, 2]", "{\"other\": 1}", "{"] {
        assert_eq!(parse_result(raw.as_bytes()), GeminiResult::Raw, "{raw:?}");
    }
}

#[test]
fn an_unsafe_model_id_is_left_out_but_its_counts_stay() {
    let json = r#"{"response": "x", "stats": {"models": {"--yolo": {"tokens": {"total": 7}}}}}"#;
    let GeminiResult::Json { usage, .. } = parse_result(json.as_bytes()) else {
        panic!("json");
    };
    let usage = usage.expect("counts");
    assert!(usage.models.is_empty());
    assert_eq!(usage.total_tokens, 7);
}

#[test]
fn a_usage_line_has_counts_and_no_cost_when_gemini_gives_none() {
    let dir = tempfile::tempdir().unwrap();
    let usage = Usage {
        models: vec!["gemini-2.5-pro".into()],
        input_tokens: 1,
        output_tokens: 2,
        cached_tokens: 3,
        thoughts_tokens: 4,
        tool_tokens: 5,
        total_tokens: 15,
    };
    append_usage(
        Some(dir.path()),
        Some("run-1"),
        Some("step-a"),
        &usage,
        USAGE_LOCK_WAIT,
    )
    .expect("written");
    append_usage(Some(dir.path()), None, None, &usage, USAGE_LOCK_WAIT).expect("written");
    let text = std::fs::read_to_string(dir.path().join(USAGE_FILE)).unwrap();
    let lines: Vec<serde_json::Value> = text
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0]["seq"], 1);
    assert_eq!(lines[1]["seq"], 2);
    assert_eq!(lines[0]["harness"], "gemini");
    assert_eq!(lines[0]["run_id"], "run-1");
    assert_eq!(lines[0]["step_id"], "step-a");
    assert_eq!(lines[0]["total_tokens"], 15);
    assert_eq!(lines[0]["models"][0], "gemini-2.5-pro");
    assert!(lines[0].get("cost_usd").is_none());
    let keys: Vec<&str> = lines[0]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    for key in &keys {
        assert!(
            !["prompt", "response", "argv", "cwd", "path"].contains(key),
            "{key}: the usage line holds counts only"
        );
    }
}

#[test]
fn no_run_directory_writes_nothing_and_warns_of_nothing() {
    let outcome = record_usage(
        &parse_result(RESULT.as_bytes()),
        None,
        None,
        None,
        Duration::ZERO,
    );
    assert_eq!(outcome, Err(NoUsage::Skipped(Skipped::NoRunDir)));
    assert_eq!(no_usage_warning(&outcome, None, None), None);
}

fn lines_in(dir: &std::path::Path) -> usize {
    std::fs::read_to_string(dir.join(USAGE_FILE))
        .map(|text| text.lines().count())
        .unwrap_or(0)
}

fn hold_lock(dir: &std::path::Path) -> std::fs::File {
    use fs2::FileExt;
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(USAGE_FILE))
        .unwrap();
    file.lock_exclusive().unwrap();
    file
}

#[test]
fn a_lock_held_past_the_wait_skips_the_line_and_warns() {
    let dir = tempfile::tempdir().unwrap();
    let _held = hold_lock(dir.path());
    let result = parse_result(RESULT.as_bytes());
    let outcome = record_usage(
        &result,
        Some(dir.path()),
        None,
        Some("step-b"),
        Duration::from_millis(100),
    );
    assert_eq!(outcome, Err(NoUsage::Skipped(Skipped::Locked)));
    let warning = no_usage_warning(&outcome, Some(dir.path()), Some("step-b")).expect("a warning");
    assert!(warning.contains(USAGE_FILE), "{warning}");
    assert!(warning.contains("step-b"), "{warning}");
    assert!(warning.contains("lock"), "{warning}");
    assert_eq!(lines_in(dir.path()), 0);
}

#[test]
fn a_lock_released_within_the_wait_still_gets_the_line() {
    let dir = tempfile::tempdir().unwrap();
    let held = hold_lock(dir.path());
    let releaser = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(150));
        drop(held);
    });
    let outcome = record_usage(
        &parse_result(RESULT.as_bytes()),
        Some(dir.path()),
        None,
        None,
        USAGE_LOCK_WAIT,
    );
    releaser.join().unwrap();
    assert_eq!(outcome, Ok(()));
    assert_eq!(lines_in(dir.path()), 1);
}

#[test]
fn every_other_reason_for_no_line_warns_inside_a_run() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("gone");
    let cases = [
        (
            record_usage(
                &GeminiResult::Raw,
                Some(dir.path()),
                None,
                None,
                Duration::ZERO,
            ),
            Some(dir.path()),
            "not its JSON result",
        ),
        (
            record_usage(
                &parse_result(br#"{"response": "x", "stats": {"models": {}}}"#),
                Some(dir.path()),
                None,
                None,
                Duration::ZERO,
            ),
            Some(dir.path()),
            "named no model",
        ),
        (
            record_usage(
                &parse_result(RESULT.as_bytes()),
                Some(&missing),
                None,
                None,
                Duration::ZERO,
            ),
            Some(missing.as_path()),
            "does not exist",
        ),
        (Err(NoUsage::CallerFormat), Some(dir.path()), "caller chose"),
        (Err(NoUsage::TooLarge), Some(dir.path()), "larger than"),
        (Err(NoUsage::Unread), Some(dir.path()), "could not be read"),
    ];
    for (outcome, run_dir, reason) in cases {
        let warning = no_usage_warning(&outcome, run_dir, None).expect("a warning");
        assert!(warning.contains(reason), "{warning}");
    }
    assert_eq!(lines_in(dir.path()), 0);
}

#[cfg(unix)]
#[test]
fn a_symlink_in_the_files_place_warns_and_is_not_followed() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("target");
    std::fs::write(&target, "").unwrap();
    std::os::unix::fs::symlink(&target, dir.path().join(USAGE_FILE)).unwrap();
    let outcome = record_usage(
        &parse_result(RESULT.as_bytes()),
        Some(dir.path()),
        None,
        None,
        Duration::ZERO,
    );
    assert!(
        matches!(outcome, Err(NoUsage::Skipped(Skipped::Open(_)))),
        "{outcome:?}"
    );
    assert!(no_usage_warning(&outcome, Some(dir.path()), None).is_some());
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "");
}

/// A child that writes its result and exits while a process it started
/// keeps both pipes open, as a backgrounded command or a stdio MCP server
/// might.
#[cfg(unix)]
#[test]
fn a_pipe_held_open_by_a_descendant_does_not_hang_the_step() {
    use std::process::{Command, Stdio};
    let script = format!(
        "sleep 3 & printf '%s' '{}'; echo warn >&2",
        RESULT.replace('\n', " ")
    );
    let mut child = Command::new("sh")
        .arg("-c")
        .arg(&script)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let reader = Reader::start(child.stdout.take(), child.stderr.take());
    assert!(child.wait().unwrap().success());
    let started = Instant::now();
    let collected = reader.gather(Duration::from_millis(500));
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(collected.still_open, ["stderr", "stdout"]);
    let Stdout::Held(stdout) = collected.stdout else {
        panic!("the result read before the grace ran out");
    };
    let GeminiResult::Json { response, usage } = parse_result(&stdout) else {
        panic!("Gemini's JSON result");
    };
    assert_eq!(response.as_deref(), Some("The answer."));
    assert!(usage.is_some());
    assert_eq!(collected.stderr_tail, b"warn\n");
}

#[cfg(unix)]
#[test]
fn pipes_that_close_are_read_to_the_end_without_waiting_out_the_grace() {
    use std::process::{Command, Stdio};
    let mut child = Command::new("sh")
        .arg("-c")
        .arg("printf 'plain'")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let reader = Reader::start(child.stdout.take(), child.stderr.take());
    child.wait().unwrap();
    let started = Instant::now();
    let collected = reader.gather(Duration::from_secs(30));
    assert!(started.elapsed() < Duration::from_secs(10));
    assert!(collected.still_open.is_empty());
    assert_eq!(collected.stdout, Stdout::Held(b"plain".to_vec()));
}

#[test]
fn a_quota_report_becomes_a_line_the_limit_reader_reads() {
    let stderr = format!(
        "Loaded cached credentials.\n{}",
        error_report(
            "TerminalQuotaError",
            "You have exhausted your capacity on this model. Your quota will reset after 1h."
        )
    );
    let line = limit_line_from_stderr(stderr.as_bytes(), 1_000).expect("a quota stop");
    let read = limit_message(line.as_bytes(), b"", 1_000).expect("a limit message");
    assert_eq!(read.kind, LimitKind::Session);
    assert_eq!(read.reset, Some(1_000 + 3600));
}

#[test]
fn a_spend_cap_report_is_a_spend_stop() {
    let stderr = error_report("TerminalQuotaError", "The spending cap has been reached.");
    let line = limit_line_from_stderr(stderr.as_bytes(), 1_000).expect("a spend stop");
    let read = limit_message(line.as_bytes(), b"", 0).expect("a limit message");
    assert_eq!(read.kind, LimitKind::Spend);
}

#[test]
fn other_reports_and_no_report_give_no_limit_line() {
    for stderr in [
        String::new(),
        "some warning\n".to_string(),
        error_report("FatalAuthenticationError", "Please set an Auth method."),
        "[ERROR] {not json".to_string(),
    ] {
        assert_eq!(
            limit_line_from_stderr(stderr.as_bytes(), 1_000),
            None,
            "{stderr:?}"
        );
    }
}
