//! An open-PR end of the goal loop that does not pause still leaves evidence.
//! These source the pause helper (`autodrive_goal_pause.sh`) and call its
//! `goal_pause_end` with a stand-in `amplihack` whose `recipe await` either
//! fails or reports that the answer has already come.

#![cfg(target_os = "linux")]

use serde_json::Value;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

fn helper() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../amplifier-bundle/tools/autodrive_goal_pause.sh")
        .canonicalize()
        .expect("the pause helper")
}

fn private_dir(path: &Path) {
    fs::create_dir_all(path).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
}

/// Runs `goal_pause_end` for a `handoff` end that exited 0, with `await_body`
/// as the stand-in's `recipe await`. Returns the printed exit and
/// loop-end.json.
fn end_with(await_body: &str) -> (String, Value) {
    let root = tempfile::tempdir().unwrap();
    let run = root.path().join("runs").join("run-1");
    let state = root.path().join("state");
    private_dir(&run);
    private_dir(&state);
    fs::write(run.join("run.json"), r#"{"recipe":"auto-drive-to-merge"}"#).unwrap();
    fs::write(run.join("resume-context.json"), "{}").unwrap();
    fs::write(
        state.join("loop-end.json"),
        r#"{"end":"handoff","detail":"needs a decision"}"#,
    )
    .unwrap();
    let bin = root.path().join("amplihack");
    fs::write(&bin, format!("#!/usr/bin/env bash\n{await_body}\n")).unwrap();
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
    let out = Command::new("bash")
        .arg("-c")
        .arg(r#". "$1"; goal_pause_end 0 "$2" "" "" false"#)
        .arg("bash")
        .arg(helper())
        .arg(&state)
        .env("GOAL_TOOL", "/bundle/tools/autodrive_pr_goal.sh")
        .env("AMPLIHACK_RUN_DIR", &run)
        .env("AMPLIHACK_BIN", &bin)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        !run.join("await.json").exists(),
        "no pause record was written"
    );
    let end: Value =
        serde_json::from_str(&fs::read_to_string(state.join("loop-end.json")).unwrap()).unwrap();
    (String::from_utf8_lossy(&out.stdout).trim().to_string(), end)
}

#[test]
fn a_failed_pause_is_recorded_as_pause_failed_and_does_not_end_zero() {
    let (exit, end) = end_with("echo 'cannot write await.json' >&2; exit 3");
    assert_eq!(exit, "1", "{end}");
    assert_eq!(end["end"], "handoff", "{end}");
    let failed = &end["pause_failed"];
    assert_eq!(failed["end"], "handoff", "{end}");
    assert_eq!(failed["exit"], 3, "{end}");
    assert!(
        failed["stderr_tail"]
            .as_str()
            .is_some_and(|s| s.contains("cannot write await.json")),
        "{end}"
    );
    assert!(end.get("paused").is_none(), "{end}");
}

#[test]
fn an_answer_that_is_already_there_is_kept_as_guidance_waiting() {
    let (exit, end) =
        end_with(r#"printf '%s\n' '{"event":"occurred","result":{"answer":"merge it"}}'; exit 0"#);
    assert_eq!(exit, "1", "{end}");
    let waiting = &end["guidance_waiting"];
    assert_eq!(waiting["end"], "handoff", "{end}");
    assert_eq!(waiting["question"], "needs a decision", "{end}");
    assert_eq!(waiting["result"]["answer"], "merge it", "{end}");
    assert!(end.get("pause_failed").is_none(), "{end}");
    assert!(end.get("paused").is_none(), "{end}");
}
