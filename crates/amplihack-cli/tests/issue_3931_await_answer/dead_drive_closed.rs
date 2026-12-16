//! A task-started drive whose process dies leaves no pause record, and
//! `recipe resume` starts it again as `process-died` with the pull request
//! it opened. When its owner closed that pull request by hand while the run
//! was down, the resumed run reads it closed at entry: it closes the run as
//! closed and builds nothing, so no second pull request is opened. The
//! build's preflight would count the closed pull request as not found and
//! build again, so the entry read is the only guard on this route.
//!
//! The run's report step then gives the closed exit as its end, not the
//! end the earlier attempt left in loop-end.json.

#![cfg(target_os = "linux")]

use super::task_drive_resume::{
    BUILD_WORK, DERIVED, LIGHT_REPLY, PR_TURN, QUICK, build_loops, drive_run_dir, merge_loops,
    pr_creates, read_json, resume, start,
};
use crate::issue_3129_build_loop::run_level::POLICY;
use crate::issue_3129_goal_loop::from_task::{inputs, task_harness};
use crate::issue_3129_goal_loop::support::{Harness, describe, git};
use serde_json::{Value, json};
use std::fs;

/// Starts `recipe` from its task until it pauses, then makes the run look
/// as a killed process leaves it: no pause record and an unfinished
/// `run.json` naming a process that no longer exists. The owner closes the
/// pull request, and the run is resumed.
fn died_then_closed(h: &Harness, recipe: &str, branch: &str) -> String {
    let out = start(h, recipe, branch);
    assert_eq!(
        out.status.code(),
        Some(super::fixture::PAUSED),
        "{}",
        describe(&out)
    );
    assert_eq!(pr_creates(h).len(), 1, "{:?}", h.calls());
    assert_eq!(merge_loops(h), 1, "{:?}", inputs(h));
    let run = drive_run_dir(h, recipe);
    assert!(run.join("resume-context.json").is_file());
    // The earlier attempt's end, which the closed run must not report.
    assert_eq!(h.loop_end()["end"], "handoff", "{}", h.loop_end());

    fs::remove_file(run.join("await.json")).unwrap();
    let _ = fs::remove_file(run.join("await-context.json"));
    let mut gone = std::process::Command::new("true").spawn().unwrap();
    let dead = gone.id();
    gone.wait().unwrap();
    let mut report = read_json(&run.join("run.json"));
    report["ended_at"] = Value::Null;
    report["outcome"] = json!("");
    report["pid"] = json!(dead);
    report["pid_start_ticks"] = json!(1);
    if let Some(map) = report.as_object_mut() {
        map.remove("paused");
    }
    fs::write(run.join("run.json"), report.to_string()).unwrap();

    fs::write(h.gh.join("closed"), "").unwrap();
    let o = resume(h, branch, &run);
    // A closed pull request is not a completed drive (#2663).
    assert_eq!(o.status.code(), Some(1), "{}", describe(&o));
    let stdout = String::from_utf8_lossy(&o.stdout).into_owned();
    let first: Value = serde_json::from_str(stdout.lines().next().unwrap_or_default())
        .unwrap_or_else(|e| panic!("{e}: {}", describe(&o)));
    assert_eq!(first["event"], "process-died", "{first}");

    assert_eq!(
        pr_creates(h).len(),
        1,
        "no second pr create: {:?}",
        h.calls()
    );
    assert_eq!(merge_loops(h), 1, "no goal-loop turn: {:?}", inputs(h));
    assert_eq!(read_json(&run.join("run.json"))["outcome"], "closed");
    stdout
}

/// The `loop_end` of the report step's summary in the resumed run's
/// output. The runner's table may cut the rest of the summary short, so only
/// the first value is read.
pub(super) fn summary_end(stdout: &str) -> Value {
    const KEY: &str = "{\"loop_end\":";
    let start = stdout
        .find(KEY)
        .unwrap_or_else(|| panic!("no report summary in: {stdout}"));
    let mut values =
        serde_json::Deserializer::from_str(&stdout[start + KEY.len()..]).into_iter::<Value>();
    values
        .next()
        .and_then(Result::ok)
        .unwrap_or_else(|| panic!("no loop_end value in: {stdout}"))
}

#[test]
fn a_dead_task_started_drive_whose_pull_request_was_closed_ends_closed() {
    let h = task_harness(false);
    h.policy(&format!("{BUILD_WORK}\n{POLICY}"));
    fs::write(h.base.join("pr-turn.sh"), PR_TURN).unwrap();
    fs::write(h.base.join("named-only"), "").unwrap();
    let stdout = died_then_closed(&h, "auto-drive-to-merge", DERIVED);
    assert_eq!(build_loops(&h), 1, "no second build: {:?}", inputs(&h));
    assert_eq!(summary_end(&stdout), "closed");
}

#[test]
fn a_dead_task_started_light_drive_whose_pull_request_was_closed_ends_closed() {
    let h = task_harness(false);
    fs::write(h.base.join("pr-turn.sh"), PR_TURN).unwrap();
    fs::write(h.base.join("light-reply.sh"), LIGHT_REPLY).unwrap();
    git(&h.repo, &["config", "user.name", "Test"]);
    git(&h.repo, &["config", "user.email", "test@example.com"]);
    let stdout = died_then_closed(&h, "auto-drive-light", QUICK);
    assert_eq!(summary_end(&stdout), "closed");
}
