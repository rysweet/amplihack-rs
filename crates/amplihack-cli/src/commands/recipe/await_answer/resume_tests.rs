use super::*;
use crate::commands::recipe::await_answer::record::{
    EventSpec, KIND_PAUSED, Resume, VERSION, write_record,
};

fn record(run_id: &str, state_dir: &str) -> AwaitRecord {
    AwaitRecord {
        version: VERSION,
        kind: KIND_PAUSED.to_string(),
        run_id: run_id.to_string(),
        recipe: "demo".to_string(),
        step: "next".to_string(),
        event: EventSpec {
            kind: "answer".to_string(),
            params: json!({"path": "/nonexistent/answer"}),
        },
        resume: Resume {
            recipe: "demo".to_string(),
            context_file: String::new(),
            working_dir: String::new(),
            autodrive_state_dir: state_dir.to_string(),
            guidance_mark: String::new(),
        },
        target: String::new(),
        owner: String::new(),
        question: String::new(),
        paused_at: String::new(),
    }
}

fn saved() -> Map<String, Value> {
    serde_json::from_value(json!({
        "task_description": "do the thing",
        "pr_number": 12,
        "no_merge": "false",
        "autodrive_authorization": "{}",
        "autodrive_dry_run": "true",
        "AMPLIHACK_HOME": "/x",
        "should_publish": "true",
        "await_result": "stale",
    }))
    .unwrap()
}

#[test]
fn a_resumed_drive_never_carries_merge_authority() {
    let rec = record("r1", "/state");
    let args = resume_context(
        &saved(),
        &rec.resume.autodrive_state_dir,
        &json!({"ok": true}),
        true,
    );
    assert!(args.contains(&"task_description=do the thing".to_string()));
    assert!(args.contains(&"pr_number=12".to_string()));
    assert!(args.contains(&"no_merge=true".to_string()));
    assert!(args.contains(&"autodrive_dry_run=true".to_string()));
    assert!(args.contains(&"autodrive_state_dir=/state".to_string()));
    assert!(args.contains(&r#"await_result={"ok":true}"#.to_string()));
    for refused in [
        "no_merge=false",
        "autodrive_authorization={}",
        "AMPLIHACK_HOME=/x",
        "should_publish=true",
        "await_result=stale",
    ] {
        assert!(!args.contains(&refused.to_string()), "{refused} kept");
    }
}

#[test]
fn another_recipe_gets_its_context_and_the_result_only() {
    let rec = record("r1", "");
    let args = resume_context(
        &saved(),
        &rec.resume.autodrive_state_dir,
        &json!("yes"),
        false,
    );
    assert!(args.contains(&"task_description=do the thing".to_string()));
    assert!(args.contains(&r#"await_result="yes""#.to_string()));
    assert!(!args.iter().any(|a| a.starts_with("no_merge=")));
    assert!(!args.iter().any(|a| a.starts_with("autodrive_")));
}

#[test]
fn a_record_path_must_be_an_absolute_await_json() {
    assert!(locate("relative/await.json").is_err());
    assert!(locate("/tmp/run/other.json").is_err());
    let (dir, path) = locate("/tmp/run/await.json").unwrap();
    assert_eq!(dir, Path::new("/tmp/run"));
    assert_eq!(path, Path::new("/tmp/run/await.json"));
    assert!(locate("../escape").is_err());
    assert!(locate(".hidden").is_err());
}

#[test]
fn a_run_with_a_pause_record_is_paused_and_one_without_is_not() {
    let dir = tempfile::tempdir().unwrap();
    let run_dir = dir.path().join("run-a");
    std::fs::create_dir(&run_dir).unwrap();
    assert!(!paused_in(&run_dir));
    write_record(&run_dir, &record("run-a", "")).unwrap();
    assert!(paused_in(&run_dir));
    // A symlink named await.json is not a pause.
    let other = dir.path().join("run-b");
    std::fs::create_dir(&other).unwrap();
    std::os::unix::fs::symlink(run_dir.join(AWAIT_FILE), other.join(AWAIT_FILE)).unwrap();
    assert!(!paused_in(&other));
}

#[test]
fn a_dead_unfinished_attempt_is_not_alive() {
    let dir = tempfile::tempdir().unwrap();
    // No run.json and no process record: nothing is alive.
    assert!(!attempt_alive(dir.path()));
    // An unfinished run.json of this live process is alive.
    let pid = std::process::id();
    let report = json!({
        "schema_version": 1, "run_id": "x", "pid": pid,
        "pid_start_ticks": crate::commands::cleanup::run_dir::pid_start_ticks(pid), "outcome": "interrupted",
    });
    std::fs::write(dir.path().join("run.json"), report.to_string()).unwrap();
    assert!(attempt_alive(dir.path()));
    // The same pid with other start ticks is a reused pid: not alive.
    let report = json!({
        "schema_version": 1, "run_id": "x", "pid": pid,
        "pid_start_ticks": 1, "outcome": "interrupted",
    });
    std::fs::write(dir.path().join("run.json"), report.to_string()).unwrap();
    assert!(!attempt_alive(dir.path()));
}

/// A second claim of a run folder fails while the first is held, and
/// succeeds once the holder lets go. Two `open`s are two open file
/// descriptions, so this is the same exclusion two processes get.
#[test]
fn a_held_claim_refuses_a_second_resume() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let first = try_claim(dir.path()).expect("first claim");
    assert!(matches!(try_claim(dir.path()), Err(ClaimError::Held)));
    let mode = std::fs::metadata(dir.path().join(RESUME_LOCK_FILE))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o077, 0, "the lock file is private: {mode:o}");
    drop(first);
    assert!(try_claim(dir.path()).is_ok(), "a released claim is free");
}

/// The lock file is opened without following a link.
#[test]
fn a_planted_link_is_not_claimed() {
    let dir = tempfile::tempdir().unwrap();
    let elsewhere = dir.path().join("elsewhere");
    std::fs::write(&elsewhere, "").unwrap();
    std::os::unix::fs::symlink(&elsewhere, dir.path().join(RESUME_LOCK_FILE)).unwrap();
    assert!(matches!(try_claim(dir.path()), Err(ClaimError::Io(_))));
}
