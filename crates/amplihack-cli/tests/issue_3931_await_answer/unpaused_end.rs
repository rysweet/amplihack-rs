//! An open-PR end of the goal loop that does not pause still leaves evidence.
//! These source the pause helper (`autodrive_goal_pause.sh`) and call its
//! `goal_pause_end` with a stand-in `amplihack` whose `recipe await` either
//! fails, pauses on an answer that is already there, or reports that answer.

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

/// How one `goal_pause_end` call is set up.
struct End<'a> {
    /// The stand-in's `recipe await` body; it sees its arguments as `$@`.
    await_body: &'a str,
    /// The goal tool: the drive goal or another.
    goal_tool: &'a str,
    /// Whether the run folder holds resume-context.json.
    resumable: bool,
    /// A folder in the way of this scratch name, so that write fails.
    blocked: Option<&'a str>,
}

impl Default for End<'_> {
    fn default() -> Self {
        Self {
            await_body: "exit 3",
            goal_tool: "/bundle/tools/autodrive_pr_goal.sh",
            resumable: true,
            blocked: None,
        }
    }
}

/// Runs `goal_pause_end` for a `handoff` end that exited 0. Returns the
/// printed exit, loop-end.json and stderr.
fn run_end(e: End<'_>) -> (String, Value, String) {
    let root = tempfile::tempdir().unwrap();
    let run = root.path().join("runs").join("run-1");
    let state = root.path().join("state");
    private_dir(&run);
    private_dir(&state);
    fs::write(run.join("run.json"), r#"{"recipe":"auto-drive-to-merge"}"#).unwrap();
    if e.resumable {
        fs::write(run.join("resume-context.json"), "{}").unwrap();
    }
    fs::write(
        state.join("loop-end.json"),
        r#"{"end":"handoff","detail":"needs a decision"}"#,
    )
    .unwrap();
    if let Some(name) = e.blocked {
        private_dir(&state.join(name));
    }
    let bin = root.path().join("amplihack");
    fs::write(&bin, format!("#!/usr/bin/env bash\n{}\n", e.await_body)).unwrap();
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
    let out = Command::new("bash")
        .arg("-c")
        .arg(r#". "$1"; goal_pause_end 0 "$2" "" "" false"#)
        .arg("bash")
        .arg(helper())
        .arg(&state)
        .env("GOAL_TOOL", e.goal_tool)
        .env("AMPLIHACK_RUN_DIR", &run)
        .env("AMPLIHACK_BIN", &bin)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(out.status.success(), "{stderr}");
    assert!(
        !run.join("await.json").exists(),
        "the stand-in writes no pause record"
    );
    let end: Value =
        serde_json::from_str(&fs::read_to_string(state.join("loop-end.json")).unwrap()).unwrap();
    (
        String::from_utf8_lossy(&out.stdout).trim().to_string(),
        end,
        stderr,
    )
}

fn end_with(await_body: &str) -> (String, Value) {
    let (exit, end, _) = run_end(End {
        await_body,
        ..End::default()
    });
    (exit, end)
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

/// The stand-in `recipe await` of an answer that is already there: with
/// --pause-if-answered it pauses (86, `occurred`), as the real one does;
/// without it it reports the event (0).
const ANSWERED: &str = r#"for a in "$@"; do
  if [ "$a" = --pause-if-answered ]; then
    printf '%s\n' '{"event":"paused","occurred":true,"exit":86}'; exit 86
  fi
done
printf '%s\n' '{"event":"occurred","result":{"answer":"merge it"}}'; exit 0"#;

#[test]
fn an_answer_that_is_already_there_pauses_so_resume_goes_on_at_once() {
    let (exit, end) = end_with(ANSWERED);
    assert_eq!(exit, "86", "{end}");
    assert_eq!(end["paused"]["exit"], 86, "{end}");
    assert_eq!(end["paused"]["answered"], true, "{end}");
    assert!(end.get("guidance_waiting").is_none(), "{end}");
    assert!(end.get("pause_failed").is_none(), "{end}");
}

#[test]
fn a_drive_end_whose_run_folder_cannot_pause_is_recorded_and_not_zero() {
    let (exit, end, stderr) = run_end(End {
        resumable: false,
        ..End::default()
    });
    assert_eq!(exit, "1", "{end}\n{stderr}");
    let failed = &end["pause_failed"];
    assert_eq!(failed["end"], "handoff", "{end}");
    assert!(failed["exit"].is_null(), "recipe await never ran: {end}");
    assert!(
        failed["stderr_tail"]
            .as_str()
            .is_some_and(|s| s.contains("resume-context.json")),
        "{end}"
    );
    assert!(end.get("paused").is_none(), "{end}");
}

#[test]
fn a_build_loop_end_keeps_its_own_exit() {
    // default-workflow's build loop shares the driver; its caller reads its
    // ends (#3427), so nothing is added and the exit stands.
    let (exit, end, _) = run_end(End {
        goal_tool: "/bundle/tools/autodrive_build_goal.sh",
        resumable: false,
        ..End::default()
    });
    assert_eq!(exit, "0", "{end}");
    assert!(end.get("pause_failed").is_none(), "{end}");
}

#[test]
fn a_failed_evidence_write_is_said_on_stderr() {
    let (exit, end, stderr) = run_end(End {
        blocked: Some(".loop-end.pause_failed"),
        ..End::default()
    });
    assert_eq!(exit, "1", "{end}");
    assert!(end.get("pause_failed").is_none(), "{end}");
    assert!(stderr.contains("could not write pause_failed"), "{stderr}");
}

#[test]
fn an_answer_that_is_already_there_is_kept_as_guidance_waiting() {
    // Only an `amplihack` that does not pause on an answer already there
    // (exit 0 despite --pause-if-answered) gets here.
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
