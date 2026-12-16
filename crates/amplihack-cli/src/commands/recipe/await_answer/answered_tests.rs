use super::*;
use serde_json::json;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

fn private_dir() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().canonicalize().unwrap().join("run-1");
    std::fs::create_dir(&dir).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    (tmp, dir)
}

fn pause(step: &str) -> Value {
    json!({"kind": "answer", "step": step})
}

#[test]
fn a_pause_is_named_by_its_step_or_else_by_its_params() {
    use super::super::record::pause_identity;
    let first = json!({"question": "Attempt 1?", "owner": "a", "target": "t", "pr_end": "p"});
    let second = json!({"question": "Attempt 2?", "pr_end": "q"});
    let named = pause_identity("question", "ask", &first);
    assert_eq!(named, json!({"kind": "question", "step": "ask"}));
    assert_eq!(named, pause_identity("question", "ask", &second));
    assert_ne!(named, pause_identity("question", "other", &first));
    assert_ne!(named, pause_identity("answer", "ask", &first));

    let unnamed = pause_identity("question", "", &first);
    assert_eq!(
        unnamed,
        json!({"kind": "question", "params": {"pr_end": "p"}})
    );
    assert_ne!(unnamed, pause_identity("question", "", &second));
}

#[test]
fn an_answer_already_recorded_is_not_appended_again() {
    let (_tmp, run) = private_dir();
    append(&run, &pause("first"), &json!("one")).unwrap();
    take(&run, &pause("first"), "attempt-2").unwrap();
    append(&run, &pause("first"), &json!("one")).unwrap();
    assert_eq!(read(&run).unwrap().len(), 1);
    append(&run, &pause("first"), &json!("two")).unwrap();
    append(&run, &pause("second"), &json!("one")).unwrap();
    assert_eq!(read(&run).unwrap().len(), 3);
}

#[test]
fn an_answer_is_taken_once_per_attempt_and_again_in_the_next() {
    let (_tmp, run) = private_dir();
    append(&run, &pause("first"), &json!("one")).unwrap();
    let path = run.join(ANSWERED_FILE);
    let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);

    assert_eq!(
        take(&run, &pause("first"), "attempt-2").unwrap(),
        Taken::Value(json!("one"))
    );
    assert_eq!(
        take(&run, &pause("first"), "attempt-2").unwrap(),
        Taken::Spent
    );
    assert_eq!(
        take(&run, &pause("second"), "attempt-2").unwrap(),
        Taken::None
    );
    assert_eq!(
        take(&run, &pause("first"), "attempt-3").unwrap(),
        Taken::Value(json!("one"))
    );
}

#[test]
fn two_identical_pauses_each_take_their_own_answer() {
    let (_tmp, run) = private_dir();
    append(&run, &pause("same"), &json!("one")).unwrap();
    assert_eq!(
        take(&run, &pause("same"), "attempt-2").unwrap(),
        Taken::Value(json!("one"))
    );
    assert_eq!(
        take(&run, &pause("same"), "attempt-2").unwrap(),
        Taken::Spent
    );
    append(&run, &pause("same"), &json!("two")).unwrap();
    assert_eq!(
        take(&run, &pause("same"), "attempt-3").unwrap(),
        Taken::Value(json!("one"))
    );
    assert_eq!(
        take(&run, &pause("same"), "attempt-3").unwrap(),
        Taken::Value(json!("two"))
    );
    assert_eq!(
        take(&run, &pause("same"), "attempt-3").unwrap(),
        Taken::Spent
    );
}

#[test]
fn outside_an_attempt_nothing_is_taken() {
    let (_tmp, run) = private_dir();
    append(&run, &pause("first"), &json!("one")).unwrap();
    assert_eq!(take(&run, &pause("first"), "").unwrap(), Taken::None);
    assert_eq!(read(&run).unwrap()[0].used_in, "");
}

#[test]
fn an_unsafe_answered_record_is_refused() {
    let (_tmp, run) = private_dir();
    append(&run, &pause("first"), &json!("one")).unwrap();
    let path = run.join(ANSWERED_FILE);

    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(read(&run).is_err());
    assert!(take(&run, &pause("first"), "attempt-2").is_err());
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();

    let real = run.join("real.json");
    std::fs::rename(&path, &real).unwrap();
    std::os::unix::fs::symlink(&real, &path).unwrap();
    assert!(read(&run).is_err(), "a symlink is refused");
    assert!(append(&run, &pause("x"), &json!(1)).is_err());
    std::fs::remove_file(&path).unwrap();

    std::fs::write(&path, b"{\"not\": \"a list\"}").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    assert!(read(&run).is_err(), "not a list of entries");

    let big = vec![b' '; MAX_CONTEXT_BYTES as usize + 1];
    std::fs::write(&path, big).unwrap();
    assert!(read(&run).is_err(), "too large");
}

#[test]
fn an_older_record_without_an_identity_derives_one() {
    use super::super::record::{AwaitRecord, EventSpec, KIND_PAUSED, Resume, VERSION};
    let raw = json!({
        "version": VERSION, "kind": KIND_PAUSED, "run_id": "run-1", "recipe": "r",
        "step": "first", "event": {"kind": "answer", "params": {"path": "/a"}},
        "resume": Resume::default(), "target": "", "owner": "", "question": "",
        "paused_at": "2026-01-01T00:00:00Z"
    });
    let record: AwaitRecord = serde_json::from_value(raw).unwrap();
    assert_eq!(record.pause_for, Value::Null);
    assert_eq!(record.identity(), pause("first"));
    let with = AwaitRecord {
        pause_for: pause("stored"),
        event: EventSpec {
            kind: "answer".into(),
            params: json!({}),
        },
        ..record
    };
    assert_eq!(with.identity(), pause("stored"));
}
