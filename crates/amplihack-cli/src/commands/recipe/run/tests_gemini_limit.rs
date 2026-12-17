//! Issue #3819: Gemini CLI's quota and spend stops read as limit stops,
//! with their kind and their relative reset.
//!
//! The inputs are the `error.type` and `error.message` fields of the JSON
//! error report Gemini CLI 0.74.0 writes to stderr under `-o json`, as its
//! own `classifyGoogleError` builds them. The line `amplihack gemini` prints
//! for them is built by [`gemini_limit_line`] and read back by the readers
//! every harness shares, so no test pins its wording.
//!
//! Wired from `recipe/run/mod.rs` with `#[cfg(test)] mod tests_gemini_limit;`.

use super::failure_class::classify_error;
use super::limit_patterns::{
    GeminiShortStop, Harness, LimitKind, gemini_limit_line, gemini_short_stop, limit_message,
    rate_limit, spend_window,
};
use super::limit_reset::parse_relative;
use super::{FailureClass, classify_failure_text};

/// 2026-10-18 08:00:00 -07:00.
const NOW: i64 = 1_792_335_600;

/// Gemini's daily quota stop, in its own words.
const DAILY: &str = "You have exhausted your daily quota on this model.";
/// A quota stop that states when it lifts.
const RESETS_IN: &str =
    "You have exhausted your capacity on this model. Your quota will reset after 2h30m15s.";
/// A spend stop: Gemini's own test is the words "spend cap" or "spending cap".
const SPEND_CAP: &str = "Your project has reached its spending cap for this billing period.";
/// A 429 Gemini retried itself and then gave up on.
const RATE: &str = "Resource has been exhausted (e.g. check quota).";
/// A server capacity shortage. Gemini CLI raises it as a `TerminalQuotaError`
/// so that it falls back to another model; amplihack decides it is not a
/// limit of the account.
const CAPACITY: &str = "No capacity available for model gemini-2.5-pro: MODEL_CAPACITY_EXHAUSTED";
/// The message Gemini CLI builds for a `RetryInfo` delay over its five-minute
/// ceiling, as `googleQuotaErrors.ts` writes it:
/// `${googleApiError.message}\nSuggested retry after ${retryInfo.retryDelay}.`
const SUGGESTED_RETRY: &str =
    "Resource has been exhausted (e.g. check quota).\nSuggested retry after 3600s.";
/// The same with a protobuf `Duration` that carries a fraction.
const SUGGESTED_RETRY_FRACTION: &str =
    "Quota exceeded for metric generate_content_requests.\nSuggested retry after 1234.074824224s.";
/// The server text Gemini CLI reads with `Please retry in ([0-9.]+(?:ms|s))`
/// when there is no `RetryInfo`, passed on unchanged.
const PLEASE_RETRY: &str = "You exceeded your current quota, please check your plan and billing details. Please retry in 34.07s.";

fn stop(error_type: &str, message: &str) -> String {
    gemini_limit_line(error_type, message, NOW)
        .unwrap_or_else(|| panic!("{error_type}: {message:?} should be a limit stop"))
}

#[test]
fn a_daily_quota_stop_is_a_session_limit_with_no_reset() {
    let line = stop("TerminalQuotaError", DAILY);
    let read = limit_message(line.as_bytes(), b"", NOW).expect("a limit message");
    assert_eq!(read.harness, Harness::Gemini);
    assert_eq!(read.kind, LimitKind::Session);
    assert_eq!(read.reset, None);
    assert_eq!(classify_failure_text(&line).0, FailureClass::UsageLimit);
}

#[test]
fn a_quota_stop_stating_a_relative_reset_carries_it() {
    let line = stop("TerminalQuotaError", RESETS_IN);
    let read = limit_message(line.as_bytes(), b"", NOW).expect("a limit message");
    assert_eq!(read.kind, LimitKind::Session);
    assert_eq!(read.reset, Some(NOW + 2 * 3600 + 30 * 60 + 15));
}

/// Gemini CLI's own terminal message for a long `RetryInfo` delay states the
/// reset as "Suggested retry after", not "reset after".
#[test]
fn geminis_suggested_retry_after_is_the_reset() {
    for (error_type, message, secs) in [
        ("TerminalQuotaError", SUGGESTED_RETRY, 3600),
        ("TerminalQuotaError", SUGGESTED_RETRY_FRACTION, 1235),
        ("RetryableQuotaError", PLEASE_RETRY, 35),
    ] {
        let line = stop(error_type, message);
        let read = limit_message(line.as_bytes(), b"", NOW).expect("a limit message");
        assert_eq!(read.kind, LimitKind::Session, "{message}");
        assert_eq!(read.reset, Some(NOW + secs), "{message}");
        let verdict = classify_error(&anyhow::anyhow!("{line}"));
        assert_eq!(
            verdict.to_json(1, "give_up")["limit_resets_at"],
            NOW + secs,
            "{message}"
        );
    }
}

/// `Please retry in` may state milliseconds; they round up to a second.
#[test]
fn a_reset_in_milliseconds_rounds_up() {
    let line = stop("RetryableQuotaError", "Rate limited. Please retry in 250ms");
    let read = limit_message(line.as_bytes(), b"", NOW).expect("a limit message");
    assert_eq!(read.reset, Some(NOW + 1));
}

/// A fragment after one anchor that does not parse does not hide a later one.
#[test]
fn an_unparsable_reset_is_passed_over_for_a_later_one() {
    let message = "Your quota will reset after a while.\nSuggested retry after 90s.";
    let line = stop("TerminalQuotaError", message);
    let read = limit_message(line.as_bytes(), b"", NOW).expect("a limit message");
    assert_eq!(read.reset, Some(NOW + 90));
}

/// A capacity stop that states a reset in Gemini CLI's own words is a limit.
#[test]
fn a_capacity_stop_with_a_suggested_retry_is_a_limit() {
    let message = format!("{CAPACITY}\nSuggested retry after 600s.");
    let line = stop("TerminalQuotaError", &message);
    let read = limit_message(line.as_bytes(), b"", NOW).expect("a limit message");
    assert_eq!(read.reset, Some(NOW + 600));
}

/// The reset is the instant counted from the stop, so a reader that comes
/// later reads the same one.
#[test]
fn the_reset_is_counted_from_the_stop_and_not_from_the_reading() {
    let line = stop("TerminalQuotaError", RESETS_IN);
    let read = limit_message(line.as_bytes(), b"", NOW + 5_000).expect("a limit message");
    assert_eq!(read.reset, Some(NOW + 9_015));
}

/// The run's verdict gives the operator the reset and the goal loop its
/// instant, also when an outer step quotes the line inside its own error.
#[test]
fn the_verdict_carries_the_stated_reset() {
    let line = stop("TerminalQuotaError", RESETS_IN);
    let instant = "2026-10-18T17:30:15Z";
    for evidence in [
        line.clone(),
        format!("[decide] amplihack gemini failed (exit 1): {line}\n[run status] failed"),
        format!(
            "an earlier stop\n{}\n{line}",
            stop("TerminalQuotaError", DAILY)
        ),
    ] {
        let verdict = classify_error(&anyhow::anyhow!("{evidence}"));
        assert_eq!(verdict.class, FailureClass::UsageLimit);
        let json = verdict.to_json(1, "give_up");
        assert_eq!(json["limit_resets_at"], NOW + 9_015, "{evidence}");
        assert!(verdict.reasoning().contains(instant), "{evidence}");
    }
}

#[test]
fn a_verdict_with_no_stated_instant_has_no_reset() {
    let claude = "You've hit your session limit \u{b7} resets 1pm (America/Los_Angeles)";
    for evidence in [
        stop("TerminalQuotaError", DAILY),
        stop("TerminalQuotaError", SPEND_CAP),
        claude.to_string(),
        // The last stop states none, so an earlier one's reset is not its.
        format!(
            "{}\n{}",
            stop("TerminalQuotaError", RESETS_IN),
            stop("TerminalQuotaError", DAILY)
        ),
        "a test asserted: 1 test failed".to_string(),
    ] {
        let verdict = classify_error(&anyhow::anyhow!("{evidence}"));
        assert!(
            verdict.to_json(1, "give_up")["limit_resets_at"].is_null(),
            "{evidence}"
        );
    }
}

#[test]
fn a_spend_cap_stop_is_a_spend_limit() {
    for error_type in ["TerminalQuotaError", "RetryableQuotaError"] {
        let line = stop(error_type, SPEND_CAP);
        let read = limit_message(line.as_bytes(), b"", NOW).expect("a limit message");
        assert_eq!(read.harness, Harness::Gemini);
        assert_eq!(read.kind, LimitKind::Spend, "{error_type}");
        assert!(read.spend());
        assert_eq!(spend_window(line.as_bytes(), b""), None);
        assert_eq!(classify_failure_text(&line).0, FailureClass::UsageLimit);
    }
}

#[test]
fn a_rate_stop_after_geminis_own_retries_is_a_session_limit() {
    let line = stop("RetryableQuotaError", RATE);
    let read = limit_message(line.as_bytes(), b"", NOW).expect("a limit message");
    assert_eq!(read.kind, LimitKind::Session);
    assert_eq!(read.reset, None);
    // It is a limit stop, not the short-lived 429 a limit wait's retry meets.
    assert!(!rate_limit(line.as_bytes(), b""));
}

#[test]
fn the_line_is_read_among_other_stderr_lines_and_as_the_last_stdout_line() {
    let line = stop("TerminalQuotaError", DAILY);
    let stderr = format!("{{\n  \"error\": {{}}\n}}\n{line}\nbye\n");
    assert!(limit_message(stderr.as_bytes(), b"", NOW).is_some());
    let stdout = format!("some answer\n{line}\n");
    assert!(limit_message(b"", stdout.as_bytes(), NOW).is_some());
}

#[test]
fn a_multi_line_message_becomes_one_line_and_keeps_its_reset() {
    let message = "Quota exceeded.\nYour quota will reset after 45m.\r\n";
    let line = stop("TerminalQuotaError", message);
    assert!(!line.contains('\n') && !line.contains('\r'));
    let read = limit_message(line.as_bytes(), b"", NOW).expect("a limit message");
    assert_eq!(read.reset, Some(NOW + 45 * 60));
}

#[test]
fn ordinary_gemini_errors_are_not_limit_stops() {
    for (error_type, message) in [
        ("FatalAuthenticationError", "Please set an Auth method."),
        ("ModelNotFoundError", "Model not found"),
        ("Error", DAILY),
        ("FatalTurnLimitedError", "Reached max session turns"),
        ("", ""),
    ] {
        assert_eq!(
            gemini_limit_line(error_type, message, NOW),
            None,
            "{error_type}"
        );
    }
}

#[test]
fn a_server_capacity_shortage_is_not_a_limit_stop() {
    for error_type in ["TerminalQuotaError", "RetryableQuotaError"] {
        assert_eq!(gemini_limit_line(error_type, CAPACITY, NOW), None);
    }
}

#[test]
fn geminis_raw_json_report_alone_is_not_a_limit_message() {
    // What Gemini writes itself, before amplihack reads it: no line of it
    // has a shape a reader holds to a position.
    let raw = include_str!("../../launch/fixtures/gemini-quota-stop-0.74.0.stderr");
    assert_eq!(limit_message(raw.as_bytes(), b"", NOW), None);
    let prefixed = format!("[ERROR] {raw}");
    assert_eq!(limit_message(prefixed.as_bytes(), b"", NOW), None);
}

#[test]
fn model_prose_quoting_the_line_mid_sentence_is_not_a_limit_message() {
    let line = stop("TerminalQuotaError", DAILY);
    let prose = format!("The step printed {line} earlier.\nDone.\n");
    assert_eq!(limit_message(b"", prose.as_bytes(), NOW), None);
}

#[test]
fn claude_and_codex_messages_are_still_read_as_theirs() {
    let claude = "You've hit your session limit \u{b7} resets 1pm (America/Los_Angeles)";
    let read = limit_message(claude.as_bytes(), b"", NOW).expect("claude");
    assert_eq!(read.harness, Harness::Claude);
    let codex = "ERROR: Your workspace is out of credits. Add credits to continue.";
    let read = limit_message(codex.as_bytes(), b"", NOW).expect("codex");
    assert_eq!(read.harness, Harness::Codex);
    assert_eq!(read.kind, LimitKind::Credits);
}

#[test]
fn the_relative_reset_reads_each_documented_form() {
    for (fragment, secs) in [
        ("2h30m15s.", 2 * 3600 + 30 * 60 + 15),
        ("45m", 45 * 60),
        ("3h", 3 * 3600),
        ("90s", 90),
        ("12.5s", 13),
        ("1.000s", 1),
        ("1H2M3S", 3723),
        ("0s", 0),
        ("1h15s", 3600 + 15),
        ("3600s.", 3600),
        ("34.074824224s", 35),
        ("250ms", 1),
        ("1000ms", 1),
        ("1500.5ms", 2),
        ("0ms", 0),
    ] {
        assert_eq!(
            parse_relative(fragment, NOW),
            Some(NOW + secs),
            "{fragment}"
        );
    }
}

#[test]
fn the_relative_reset_is_bounded_and_never_guessed() {
    for fragment in [
        "",
        "soon",
        "2 hours",
        "5d",
        "2h30",
        "30m2h",
        "1234567s",
        "169h",
        "2hours",
        "1.s",
        "-5m",
        "\u{1b}[31m5m",
        "5mss",
        "5ms5",
        "1h5ms",
        "1234567890ms",
        ".5ms",
    ] {
        assert_eq!(parse_relative(fragment, NOW), None, "{fragment:?}");
    }
    assert_eq!(parse_relative("168h", NOW), Some(NOW + 168 * 3600));
}

/// Issue #3819: the stops `amplihack gemini` starts Gemini again after,
/// since the runner's own retry is off for a Gemini run.
#[test]
fn short_lived_stops_are_the_capacity_ones_short_resets_and_retryable_429s() {
    for (error_type, message, reset) in [
        ("TerminalQuotaError", CAPACITY, None),
        ("RetryableQuotaError", CAPACITY, None),
        ("RetryableQuotaError", RATE, None),
        ("RetryableQuotaError", PLEASE_RETRY, Some(NOW + 35)),
        (
            "TerminalQuotaError",
            "Quota exceeded. Please retry in 250ms",
            Some(NOW + 1),
        ),
        (
            "TerminalQuotaError",
            "Your quota will reset after 5m.",
            Some(NOW + 300),
        ),
    ] {
        assert_eq!(
            gemini_short_stop(error_type, message, NOW),
            Some(GeminiShortStop { reset }),
            "{error_type}: {message}"
        );
    }
}

#[test]
fn long_resets_spend_caps_and_other_errors_are_not_short_lived() {
    for (error_type, message) in [
        ("TerminalQuotaError", SUGGESTED_RETRY),
        ("TerminalQuotaError", SUGGESTED_RETRY_FRACTION),
        ("TerminalQuotaError", RESETS_IN),
        ("TerminalQuotaError", DAILY),
        ("TerminalQuotaError", "Your quota will reset after 5m1s."),
        ("TerminalQuotaError", SPEND_CAP),
        ("RetryableQuotaError", SPEND_CAP),
        ("FatalAuthenticationError", CAPACITY),
        ("Error", RATE),
    ] {
        assert_eq!(
            gemini_short_stop(error_type, message, NOW),
            None,
            "{error_type}: {message}"
        );
    }
}
