//! Issue #3599: the two new classes, and a Codex login refusal read against a
//! stand-in account reading. The stand-in is a shell script given as the
//! reader's program, so no real Codex runs and no login folder is read.

use super::super::failure_class::{FailureClass, FailureVerdict, classify_failure_text};
use super::super::failure_markers::{AUTHENTICATION_MARKERS, SERVICE_CONNECTION_MARKERS};
use super::{ACCOUNT_LIMIT_SIGNAL, reclass_with};
use crate::test_support::write_executable;
use std::path::{Path, PathBuf};
use std::time::Duration;

const CONNECTION: &str = "agent step failed: Codex exec failed with status exit status: 1: service connection failed; check connectivity and service availability";
const AUTH: &str = "agent step failed: Codex exec failed with status exit status: 1: authentication rejected; check Codex login and credentials";

/// The reader's handshake, then one answer, then it lingers until stdin ends.
fn reader(dir: &Path, answer: &str) -> PathBuf {
    let body = format!(
        r#"#!/bin/sh
echo call >> "{calls}"
IFS= read -r init || exit 65
printf '%s\n' '{{"id":1,"result":{{"userAgent":"stand-in/0.0"}}}}'
IFS= read -r note || exit 66
IFS= read -r req || exit 67
printf '%s\n' '{answer}'
exec cat >/dev/null
"#,
        calls = dir.join("calls").display()
    );
    let path = dir.join("codex");
    write_executable(&path, &body);
    path
}

fn window(used: u32) -> String {
    format!(
        r#"{{"id":2,"result":{{"rateLimits":{{"primary":{{"usedPercent":{used},"windowDurationMins":300,"resetsAt":1794001200}},"secondary":{{"usedPercent":40,"windowDurationMins":10080,"resetsAt":1794470400}},"credits":null,"planType":"plus","rateLimitReachedType":null,"ordinaryUsageAllowed":true}}}}}}"#
    )
}

fn verdict(text: &str) -> FailureVerdict {
    let (class, signal) = classify_failure_text(text);
    FailureVerdict {
        class,
        signal,
        evidence: text.to_owned(),
        failed_steps: vec!["agent".into()],
        completed_steps: Vec::new(),
        structural_refusal: false,
    }
}

fn calls(dir: &Path) -> usize {
    std::fs::read_to_string(dir.join("calls"))
        .map(|t| t.lines().count())
        .unwrap_or(0)
}

#[test]
fn the_codex_connection_category_has_its_own_class() {
    let (class, signal) = classify_failure_text(CONNECTION);
    assert_eq!(class, FailureClass::ServiceConnection);
    assert_eq!(class.as_str(), "service_connection");
    assert_eq!(signal, Some(SERVICE_CONNECTION_MARKERS[0]));
    assert!(!class.is_mechanically_retryable());
}

/// Claude Code's own messages once its retries are spent, as they reach the
/// runner through the step's wrapper.
#[test]
fn the_claude_connection_messages_have_the_connection_class() {
    for text in [
        "amplihack claude failed (exit 1): API Error: Unable to connect to API (ECONNREFUSED)",
        "amplihack claude failed (exit 1): Unable to connect to API (ConnectionRefused)",
        "amplihack claude failed (exit 1): Unable to connect to API. Check your internet connection",
    ] {
        let (class, signal) = classify_failure_text(text);
        assert_eq!(class, FailureClass::ServiceConnection, "{text}");
        assert!(
            signal.is_some_and(|m| m.starts_with("unable to connect to api")),
            "{text}"
        );
    }
}

/// A certificate fault needs a person to change the trust store or proxy, so
/// Claude's SSL messages must not take the service wait.
#[test]
fn a_claude_certificate_fault_is_not_a_connection_failure() {
    for text in [
        "Unable to connect to API: SSL certificate has expired",
        "Unable to connect to API: SSL certificate verification failed (UNABLE_TO_GET_ISSUER_CERT)",
        "Unable to connect to API: Self-signed certificate detected (SELF_SIGNED_CERT_IN_CHAIN)",
    ] {
        assert_ne!(
            classify_failure_text(text).0,
            FailureClass::ServiceConnection,
            "{text}"
        );
    }
}

#[test]
fn the_codex_login_category_has_its_own_class() {
    let (class, signal) = classify_failure_text(AUTH);
    assert_eq!(class, FailureClass::Authentication);
    assert_eq!(class.as_str(), "authentication");
    assert_eq!(signal, Some(AUTHENTICATION_MARKERS[0]));
    assert!(!class.is_mechanically_retryable());
}

#[test]
fn the_two_categories_no_longer_share_a_signature() {
    assert_ne!(
        classify_failure_text(CONNECTION),
        classify_failure_text(AUTH)
    );
}

#[test]
fn a_named_usage_limit_still_wins_over_the_new_classes() {
    let text = format!(
        "{AUTH}\nCodex exec failed with status exit status: 1: service rate limit; retry later or check account quota"
    );
    assert_eq!(classify_failure_text(&text).0, FailureClass::UsageLimit);
}

#[test]
fn a_login_refusal_from_an_account_at_its_limit_is_a_usage_limit() {
    let dir = tempfile::tempdir().unwrap();
    let bin = reader(dir.path(), &window(100));
    let mut v = verdict(AUTH);
    reclass_with(&mut v, bin.as_os_str(), dir.path(), Duration::from_secs(20));
    assert_eq!(v.class, FailureClass::UsageLimit);
    assert_eq!(v.signal, Some(ACCOUNT_LIMIT_SIGNAL));
    assert_eq!(calls(dir.path()), 1);
}

#[test]
fn a_login_refusal_from_an_account_with_room_stays_authentication() {
    let dir = tempfile::tempdir().unwrap();
    let bin = reader(dir.path(), &window(60));
    let mut v = verdict(AUTH);
    reclass_with(&mut v, bin.as_os_str(), dir.path(), Duration::from_secs(20));
    assert_eq!(v.class, FailureClass::Authentication);
    assert_eq!(v.signal, Some(AUTHENTICATION_MARKERS[0]));
    assert_eq!(v.evidence, AUTH, "an account with room adds no evidence");
    assert_eq!(calls(dir.path()), 1);
}

#[test]
fn a_failed_reading_keeps_the_class_and_adds_evidence() {
    let dir = tempfile::tempdir().unwrap();
    let bin = reader(dir.path(), "not json");
    let mut v = verdict(AUTH);
    reclass_with(&mut v, bin.as_os_str(), dir.path(), Duration::from_secs(20));
    assert_eq!(v.class, FailureClass::Authentication);
    assert!(v.evidence.len() > AUTH.len());
    assert!(v.evidence.starts_with(AUTH));
}

#[test]
fn no_reading_is_taken_for_any_other_class() {
    let dir = tempfile::tempdir().unwrap();
    let bin = reader(dir.path(), &window(100));
    for text in [CONNECTION, "error: 3 tests failed", "nothing known"] {
        let mut v = verdict(text);
        let before = v.class;
        reclass_with(&mut v, bin.as_os_str(), dir.path(), Duration::from_secs(20));
        assert_eq!(v.class, before);
    }
    assert_eq!(calls(dir.path()), 0);
}
