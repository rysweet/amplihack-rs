use super::record::*;
use super::*;
use std::os::unix::fs::PermissionsExt;

fn private_dir() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().canonicalize().unwrap().join("run-1");
    std::fs::create_dir(&dir).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    (tmp, dir)
}

fn args(kind: &str, params: &str, run_dir: &Path) -> AwaitArgs {
    AwaitArgs {
        kind: kind.to_string(),
        params: Some(params.to_string()),
        run_dir: Some(run_dir.display().to_string()),
        recipe: Some("auto-drive-to-merge".to_string()),
        step: Some("autodrive-loop".to_string()),
        owner: Some("maintainer".to_string()),
        question: Some("Which way?".to_string()),
        ..AwaitArgs::default()
    }
}

#[test]
fn a_pause_writes_a_private_record_and_returns_86() {
    let (_tmp, run) = private_dir();
    let missing = run.join("answer.txt");
    let params = json!({"path": missing.display().to_string()}).to_string();
    assert_eq!(
        pause(&args("answer", &params, &run)).unwrap().0,
        PAUSED_EXIT
    );
    let path = run.join(AWAIT_FILE);
    let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    let record = read_record(&path).unwrap();
    assert_eq!(record.kind, KIND_PAUSED);
    assert_eq!(record.run_id, "run-1");
    assert_eq!(record.event.kind, "answer");
    assert_eq!(record.step, "autodrive-loop");
}

#[test]
fn an_event_that_already_happened_does_not_pause() {
    let (_tmp, run) = private_dir();
    let answer = run.join("answer.txt");
    std::fs::write(&answer, "yes").unwrap();
    let params = json!({"path": answer.display().to_string()}).to_string();
    assert_eq!(pause(&args("answer", &params, &run)).unwrap().0, 0);
    assert!(!run.join(AWAIT_FILE).exists());
}

/// Issue #3951: a resumed step given its own result back succeeds and
/// writes no record. A result of another kind, or of the same kind but for
/// another pause, is not an answer.
#[test]
fn a_step_given_its_result_back_asks_nothing() {
    let (_tmp, run) = private_dir();
    let mut given = args("question", "{}", &run);
    let own = pause_identity(
        "question",
        "autodrive-loop",
        &json!({"question": "Which way?", "owner": "maintainer"}),
    );
    let other = pause_identity("question", "other-step", &json!({"question": "Which way?"}));
    for wrong in [
        json!({"event": "occurred", "kind": "answer", "result": {}, "for": own}),
        json!({"event": "occurred", "kind": "question", "result": {}, "for": other}),
        json!({"event": "occurred", "kind": "question", "result": {}}),
    ] {
        given.answered = Some(wrong.to_string());
        assert_eq!(pause(&given).unwrap().0, PAUSED_EXIT, "{wrong}");
        assert_eq!(read_record(&run.join(AWAIT_FILE)).unwrap().pause_for, own);
        std::fs::remove_file(run.join(AWAIT_FILE)).unwrap();
    }
    let result = json!({"event": "occurred", "kind": "question",
                        "result": {"entry": "e1"}, "for": own});
    given.answered = Some(result.to_string());
    let (code, line) = pause(&given).unwrap();
    assert_eq!(code, 0);
    assert_eq!(line, result);
    assert!(!run.join(AWAIT_FILE).exists());
}

#[test]
fn a_question_takes_its_params_from_the_flags() {
    let (_tmp, run) = private_dir();
    assert_eq!(pause(&args("question", "{}", &run)).unwrap().0, PAUSED_EXIT);
    let record = read_record(&run.join(AWAIT_FILE)).unwrap();
    assert_eq!(record.event.params["owner"], "maintainer");
    assert_eq!(record.event.params["question"], "Which way?");
}

#[test]
fn bad_kinds_params_and_folders_fail_without_a_record() {
    let (_tmp, run) = private_dir();
    assert!(pause(&args("Bad Kind", "{}", &run)).is_err());
    assert!(pause(&args("answer", "[]", &run)).is_err());
    assert!(pause(&args("answer", "{\"path\":\"rel\"}", &run)).is_err());
    assert!(pause(&args("pr-merge", "{\"repo\":\"o/r\"}", &run)).is_err());
    let mut no_dir = args("question", "{}", &run);
    no_dir.run_dir = Some("relative".to_string());
    assert!(pause(&no_dir).is_err());
    assert!(!run.join(AWAIT_FILE).exists());
}

#[test]
fn the_saved_context_leaves_out_secrets() {
    let (_tmp, run) = private_dir();
    let mut map = Map::new();
    map.insert("issue_number".into(), json!("3931"));
    map.insert("GH_TOKEN".into(), json!("x"));
    map.insert("api_key".into(), json!("y"));
    write_context(&run, &map).unwrap();
    let bytes = std::fs::read(run.join(AWAIT_CONTEXT_FILE)).unwrap();
    let back: Map<String, Value> = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(back.len(), 1);
    assert_eq!(back["issue_number"], "3931");
}

#[test]
fn the_run_inputs_are_saved_private_and_without_secrets() {
    let (_tmp, run) = private_dir();
    let mut inputs = std::collections::BTreeMap::new();
    inputs.insert("task_description".to_string(), "build it".to_string());
    inputs.insert("GH_TOKEN".to_string(), "x".to_string());
    let file = Path::new("/bundle/recipes/build.yaml");
    write_resume_context(&run, &inputs, Some(file)).unwrap();
    assert_eq!(
        read_resume_recipe(&run).unwrap().as_deref(),
        Some(Path::new("/bundle/recipes/build.yaml"))
    );
    let path = run.join(RESUME_CONTEXT_FILE);
    let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    let back: Map<String, Value> = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(back.len(), 1);
    assert_eq!(back["task_description"], "build it");

    // A later attempt started by name leaves no recipe file behind.
    write_resume_context(&run, &inputs, None).unwrap();
    assert_eq!(read_resume_recipe(&run).unwrap(), None);
}

fn sample(run_id: &str) -> AwaitRecord {
    AwaitRecord {
        version: VERSION,
        kind: KIND_PAUSED.into(),
        run_id: run_id.into(),
        recipe: "r".into(),
        step: "s".into(),
        event: EventSpec {
            kind: "question".into(),
            params: json!({}),
        },
        resume: Resume::default(),
        target: String::new(),
        owner: String::new(),
        question: String::new(),
        paused_at: now_rfc3339(),
        pause_for: Value::Null,
    }
}

#[test]
fn unsafe_records_are_refused() {
    let (_tmp, run) = private_dir();
    let path = write_record(&run, &sample("ok-1")).unwrap();
    assert!(read_record(&path).is_ok());

    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(matches!(read_record(&path), Err(RecordError::Refused(..))));
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();

    let link = run.join("link.json");
    std::os::unix::fs::symlink(&path, &link).unwrap();
    assert!(matches!(read_record(&link), Err(RecordError::Refused(..))));

    let big = run.join("big.json");
    std::fs::write(&big, vec![b' '; MAX_RECORD_BYTES as usize + 1]).unwrap();
    std::fs::set_permissions(&big, std::fs::Permissions::from_mode(0o600)).unwrap();
    assert!(matches!(read_record(&big), Err(RecordError::Refused(..))));

    let bad_id = run.join("bad.json");
    let mut value = serde_json::to_value(sample("ok-1")).unwrap();
    value["run_id"] = json!("../x");
    std::fs::write(&bad_id, serde_json::to_vec(&value).unwrap()).unwrap();
    std::fs::set_permissions(&bad_id, std::fs::Permissions::from_mode(0o600)).unwrap();
    assert!(matches!(
        read_record(&bad_id),
        Err(RecordError::Refused(..))
    ));

    assert!(write_record(&run, &sample("../x")).is_err());
    assert!(matches!(
        read_record(&run.join("none.json")),
        Err(RecordError::Missing(_))
    ));
}

#[test]
fn an_answer_already_there_still_pauses_with_pause_if_answered() {
    let (_tmp, run) = private_dir();
    let answer = run.join("answer.txt");
    std::fs::write(&answer, "go on").unwrap();
    let params = json!({"path": answer.display().to_string()}).to_string();
    // Without the flag the step goes on and nothing is recorded.
    let (code, line) = pause(&args("answer", &params, &run)).unwrap();
    assert_eq!(code, 0);
    assert_eq!(line["event"], "occurred");
    assert!(!run.join(AWAIT_FILE).exists());
    // With it the run pauses, and the record says the event has happened.
    let mut with_flag = args("answer", &params, &run);
    with_flag.pause_if_answered = true;
    let (code, line) = pause(&with_flag).unwrap();
    assert_eq!(code, PAUSED_EXIT);
    assert_eq!(line["event"], "paused");
    assert_eq!(line["occurred"], true);
    let record = read_record(&run.join(AWAIT_FILE)).unwrap();
    assert_eq!(record.event.kind, "answer");
}

#[test]
fn a_malformed_after_is_refused_at_pause_time() {
    let (_tmp, run) = private_dir();
    for after in [json!("yesterday"), json!(-1), json!(1.5), json!(true)] {
        let params =
            json!({"comment_on": "https://github.com/o/r/pull/1", "after": after}).to_string();
        let error = pause(&args("answer", &params, &run)).unwrap_err();
        assert!(format!("{error:#}").contains("after"), "{after}: {error:#}");
        assert!(!run.join(AWAIT_FILE).exists(), "{after}");
    }
    let params =
        json!({"comment_on": "https://github.com/o/r/pull/1", "author": "a b"}).to_string();
    assert!(pause(&args("answer", &params, &run)).is_err());
}

/// The time of a pause is taken after the check: a comment written while
/// GitHub was being read is from before the pause, and does not answer it.
#[test]
fn the_time_of_a_pause_follows_the_read() {
    let host = crate::test_support::host_path();
    let _lock = crate::test_support::env_lock()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (tmp, run) = private_dir();
    let read = tmp.path().join("read");
    let script = format!("#!/bin/sh\n: > '{}'\nexit 75\n", read.display());
    let gh = tmp.path().join("gh");
    std::fs::write(&gh, script).unwrap();
    std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o700)).unwrap();
    let mut path = std::ffi::OsString::from(tmp.path());
    path.push(":");
    path.push(host);
    let mut env = crate::test_support::EnvGuard::capture(&[]);
    env.assign("PATH", path);

    let params = json!({"comment_on": "https://github.com/o/r/pull/1"}).to_string();
    let now = || {
        let second = if read.exists() { 2 } else { 0 };
        format!("2026-12-01T12:00:0{second}Z")
    };
    let (code, _) = pause_at(&args("answer", &params, &run), now).unwrap();
    assert_eq!(code, PAUSED_EXIT);
    let record = read_record(&run.join(AWAIT_FILE)).unwrap();
    assert_eq!(record.paused_at, "2026-12-01T12:00:02Z");
    assert_eq!(record.event.params["after"], "2026-12-01T12:00:02Z");
}
