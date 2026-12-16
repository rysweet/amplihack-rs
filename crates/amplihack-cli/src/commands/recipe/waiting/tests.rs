use super::open_decisions::answered_after;
use super::paused::event_summary;
use super::text::{compact_age, text_line};
use chrono::{DateTime, Utc};
use serde_json::json;

#[test]
fn ages_are_compact_and_unknown_is_a_dash() {
    assert_eq!(compact_age(None), "-");
    assert_eq!(compact_age(Some(59)), "0m");
    assert_eq!(compact_age(Some(7_980)), "2h13m");
    assert_eq!(compact_age(Some(3 * 86_400 + 4 * 3_600)), "3d4h");
}

#[test]
fn an_entry_newer_than_the_record_answers_it() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().canonicalize().unwrap().join("guidance");
    std::fs::create_dir(&dir).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    let created: DateTime<Utc> = "2026-11-26T10:00:00Z".parse().unwrap();
    std::fs::write(dir.join("20261126T095959.000000000Z-1-0.md"), "x").unwrap();
    assert!(!answered_after(created, std::slice::from_ref(&dir)));
    std::fs::write(dir.join("20261126T100001.000000000Z-1-0.md"), "x").unwrap();
    assert!(answered_after(created, &[dir]));
}

#[test]
fn a_text_line_has_six_tab_separated_fields() {
    let item = json!({"kind": "waiting", "class": "owner", "age_seconds": 60,
            "owner": "o\tx", "question": "q", "run_id": "r"});
    let line = text_line(&item);
    assert_eq!(line.split('\t').count(), 6);
    assert_eq!(line.split('\t').nth(1), Some("owner"));
    assert_eq!(line.split('\t').nth(4), Some("q"));
    let open = json!({"kind": "open-decisions", "questions": ["a", "b"], "run_id": "r"});
    let line = text_line(&open);
    assert_eq!(line.split('\t').nth(1), Some("-"));
    assert_eq!(line.split('\t').nth(2), Some("-"));
    assert_eq!(line.split('\t').nth(3), Some("-"));
}

#[test]
fn a_class_wait_shows_its_service_and_account_and_no_owner() {
    for class in ["service_connection", "usage_limit"] {
        let item = json!({"kind": "waiting", "class": class, "service": "codex",
                "account": "acct-b", "owner": "stale", "question": "stale", "run_id": "r"});
        let line = text_line(&item);
        let fields: Vec<&str> = line.split('\t').collect();
        assert_eq!(fields.len(), 6, "{line}");
        assert_eq!(fields[1], class);
        assert!(fields[3].starts_with("codex"), "{line}");
        assert!(fields[3].contains("acct-b"), "{line}");
        assert!(!fields.contains(&"stale"), "{line}");
    }
}

#[test]
fn a_paused_entry_is_one_six_field_line_with_its_event_kind() {
    let item = json!({"kind": "paused", "class": "pr-merge", "age_seconds": 120,
        "owner": "", "question": "pull request o/r#5 merged or closed", "run_id": "r"});
    let fields: Vec<String> = text_line(&item).split('\t').map(str::to_string).collect();
    assert_eq!(fields.len(), 6);
    assert_eq!(fields[0], "paused");
    assert_eq!(fields[1], "pr-merge");
    assert_eq!(fields[3], "-");
}

#[test]
fn an_event_summary_names_what_the_run_waits_for() {
    let pr = event_summary("pr-merge", &json!({"repo": "o/r", "pr": 5}));
    assert!(pr.contains("o/r#5"), "{pr}");
    let check = event_summary("check", &json!({"repo": "o/r", "ref": "abc"}));
    assert!(check.contains("abc"), "{check}");
    assert!(event_summary("chat", &json!({})).contains("chat"));
}
