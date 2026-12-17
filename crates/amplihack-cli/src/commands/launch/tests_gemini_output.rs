//! Issue #3819: a headless Gemini launch's JSON result becomes the step's
//! answer, a usage line and, for a quota stop, a limit line.

use super::gemini_output::{
    GeminiResult, USAGE_FILE, Usage, append_usage, limit_line_from_stderr, parse_result,
};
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
    append_usage(Some(dir.path()), Some("run-1"), Some("step-a"), &usage);
    append_usage(Some(dir.path()), None, None, &usage);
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
fn no_run_directory_writes_nothing() {
    append_usage(None, None, None, &Usage::default());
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
    let line = limit_line_from_stderr(stderr.as_bytes()).expect("a quota stop");
    let read = limit_message(line.as_bytes(), b"", 1_000).expect("a limit message");
    assert_eq!(read.kind, LimitKind::Session);
    assert_eq!(read.reset, Some(1_000 + 3600));
}

#[test]
fn a_spend_cap_report_is_a_spend_stop() {
    let stderr = error_report("TerminalQuotaError", "The spending cap has been reached.");
    let line = limit_line_from_stderr(stderr.as_bytes()).expect("a spend stop");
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
            limit_line_from_stderr(stderr.as_bytes()),
            None,
            "{stderr:?}"
        );
    }
}
