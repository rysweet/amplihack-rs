//! Issue #3827: agy's quota and credit stops read as limit stops, with their
//! kind and their reset.
//!
//! The inputs are the JSON objects agy 1.6.1 prints after `AGY_ERROR: ` on
//! stderr when a headless turn ends on a model or agent error. Its release
//! notes name what the object carries: a canonical status, an HTTP or gRPC
//! code, whether the error is retryable, an error id, and in its shortest
//! form a `short_error` message. The line `amplihack agy` prints for a stop
//! is built by [`agy_limit_line`] and read back by the readers every harness
//! shares, so no test pins its wording.
//!
//! Wired from `recipe/run/mod.rs` with `#[cfg(test)] mod tests_agy_limit;`.

use serde_json::{Value, json};

use super::failure_class::classify_error;
use super::limit_patterns::{Harness, LimitKind, agy_limit_line, limit_message, stated_instant};
use super::{FailureClass, classify_failure_text};

/// 2026-12-21 12:00:00 UTC.
const NOW: i64 = 1_797_854_400;

fn stop(report: &Value) -> String {
    agy_limit_line(report, NOW).unwrap_or_else(|| panic!("{report} should be a limit stop"))
}

#[test]
fn a_resource_exhausted_status_is_a_session_limit() {
    let line = stop(&json!({
        "status": "RESOURCE_EXHAUSTED",
        "code": 429,
        "retryable": false,
        "short_error": "Model quota exhausted",
    }));
    let read = limit_message(line.as_bytes(), b"", NOW).expect("a limit message");
    assert_eq!(read.harness, Harness::Agy);
    assert_eq!(read.kind, LimitKind::Session);
    assert_eq!(read.reset, None);
    assert_eq!(classify_failure_text(&line).0, FailureClass::UsageLimit);
}

#[test]
fn agys_own_usage_limit_words_are_a_limit_without_a_status() {
    let line = stop(&json!({"short_error": "5-hour usage limit reached"}));
    let read = limit_message(line.as_bytes(), b"", NOW).expect("a limit message");
    assert_eq!(read.harness, Harness::Agy);
    assert_eq!(read.kind, LimitKind::Session);
}

#[test]
fn a_reset_time_field_is_the_stated_reset() {
    let line = stop(&json!({
        "status": "RESOURCE_EXHAUSTED",
        "short_error": "Usage limit reached",
        "reset_time": "2026-12-21T14:30:00Z",
    }));
    let read = limit_message(line.as_bytes(), b"", NOW).expect("a limit message");
    assert_eq!(read.reset, Some(NOW + 2 * 3600 + 1800));
    assert_eq!(stated_instant(&line).map(|(at, _)| at), read.reset);
    let verdict = classify_error(&anyhow::anyhow!("{line}"));
    assert_eq!(verdict.limit_resets_at(), read.reset);
}

#[test]
fn a_retry_after_seconds_field_counts_from_the_stop() {
    let line = stop(&json!({
        "status": "RESOURCE_EXHAUSTED",
        "retryable": false,
        "retry_after_seconds": 3600,
    }));
    let read = limit_message(line.as_bytes(), b"", NOW).expect("a limit message");
    assert_eq!(read.reset, Some(NOW + 3600));
}

#[test]
fn a_relative_reset_in_the_message_counts_from_the_stop() {
    let line = stop(&json!({
        "status": "RESOURCE_EXHAUSTED",
        "short_error": "Quota exhausted. Your quota will reset after 2h30m15s.",
    }));
    let read = limit_message(line.as_bytes(), b"", NOW).expect("a limit message");
    assert_eq!(read.reset, Some(NOW + 2 * 3600 + 30 * 60 + 15));
}

#[test]
fn a_weekly_quota_is_a_weekly_limit() {
    let line = stop(&json!({
        "status": "RESOURCE_EXHAUSTED",
        "short_error": "Weekly usage limit reached",
    }));
    let read = limit_message(line.as_bytes(), b"", NOW).expect("a limit message");
    assert_eq!(read.kind, LimitKind::Weekly);
}

#[test]
fn out_of_credits_is_a_credit_limit_with_no_reset() {
    let line = stop(&json!({
        "status": "RESOURCE_EXHAUSTED",
        "short_error": "Out of credits",
        "retry_after_seconds": 60,
    }));
    let read = limit_message(line.as_bytes(), b"", NOW).expect("a limit message");
    assert_eq!(read.kind, LimitKind::Credits);
    assert_eq!(read.reset, None);
}

#[test]
fn a_spending_cap_is_a_spend_limit_with_no_reset() {
    let line = stop(&json!({
        "code": 429,
        "short_error": "Your project has reached its spending cap. Retry after 3600s.",
    }));
    let read = limit_message(line.as_bytes(), b"", NOW).expect("a limit message");
    assert_eq!(read.kind, LimitKind::Spend);
    assert_eq!(read.reset, None);
}

#[test]
fn a_retryable_rate_limit_with_no_reset_is_not_a_limit_of_the_account() {
    let report = json!({
        "status": "RESOURCE_EXHAUSTED",
        "code": 429,
        "retryable": true,
        "short_error": "Model rate limited",
    });
    assert_eq!(agy_limit_line(&report, NOW), None);
}

#[test]
fn a_capacity_shortage_with_no_reset_is_not_a_limit_of_the_account() {
    let report = json!({
        "status": "RESOURCE_EXHAUSTED",
        "short_error": "No capacity available: MODEL_CAPACITY_EXHAUSTED",
    });
    assert_eq!(agy_limit_line(&report, NOW), None);
}

#[test]
fn other_errors_are_not_limit_stops() {
    for report in [
        json!({"status": "UNAVAILABLE", "code": 503, "short_error": "service unavailable"}),
        json!({"status": "PERMISSION_DENIED", "code": 403, "short_error": "permission denied"}),
        json!({"short_error": "print timeout after 10s"}),
        json!({}),
    ] {
        assert_eq!(agy_limit_line(&report, NOW), None, "{report}");
    }
}

#[test]
fn a_nested_error_object_is_read() {
    let line = stop(&json!({
        "error": {"status": "RESOURCE_EXHAUSTED", "message": "Usage limit reached"},
    }));
    assert!(limit_message(line.as_bytes(), b"", NOW).is_some());
}

#[test]
fn the_message_is_one_line_and_bounded() {
    let long = format!("Usage limit reached\n{}", "x".repeat(5_000));
    let line = stop(&json!({"status": "RESOURCE_EXHAUSTED", "short_error": long}));
    assert!(!line.contains('\n'));
    assert!(line.chars().count() < 600);
}

#[test]
fn the_agy_harness_is_named_agy_and_tried_after_gemini() {
    assert_eq!(Harness::Agy.as_str(), "agy");
    let at = |h| Harness::ALL.iter().position(|x| *x == h);
    assert!(at(Harness::Agy) > at(Harness::Gemini));
}

#[test]
fn a_model_quoting_the_line_mid_sentence_in_stdout_is_not_a_stop() {
    let line = stop(&json!({"status": "RESOURCE_EXHAUSTED", "short_error": "Usage limit reached"}));
    let prose = format!("The tool said {line} earlier.\n");
    assert_eq!(limit_message(b"", prose.as_bytes(), NOW), None);
}
