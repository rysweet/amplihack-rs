//! A drive started from a task names no pull request and no branch in its
//! inputs. Its build derives a branch from the task and opens the pull
//! request. When the run pauses on a question after that and is resumed, it
//! goes on with the pull request it opened. Without that, the resumed run
//! builds again, finds its derived branch already holding work, moves to a
//! new free branch name and opens a second pull request there.
//!
//! This runs the real auto-drive-to-merge recipe from a task, with the
//! from-task harness: the real composer, default-workflow and goal loops, a
//! stand-in agent and gh. The stand-in gh lists a pull request only for its
//! own head branch, as GitHub does, and the build's preflight finds it only
//! when the run names its number. The resumed run uses the real recipe
//! runner. Results are read from the stand-in's call log and the loop
//! records.

#![cfg(target_os = "linux")]

use crate::issue_3129_build_loop::run_level::POLICY;
use crate::issue_3129_goal_loop::from_task::{TASK, inputs, task_harness};
use crate::issue_3129_goal_loop::support::{Harness, PR_URL, describe};
use serde_json::Value;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

/// The branch the build derives from the task when no branch is named.
const DERIVED: &str = "feat/issue-463-build-the-widget-pr";

/// The build turn's work: commit the change in the build's worktree and push
/// it, as the builder does, before the build policy opens the pull request.
const BUILD_WORK: &str = r#"
wt="$(jq -r '.goal.worktree // empty' "$TURN/reading.json")"
if [ -n "$wt" ] && [ "$(git -C "$wt" rev-list --count origin/main..HEAD)" = 0 ]; then
  echo built > "$wt/widget-built.txt"
  git -C "$wt" add widget-built.txt
  git -C "$wt" commit -qm "Build the widget"
  git -C "$wt" push -q -u origin HEAD
fi
"#;

/// The merge loop's turn: hand the decision to the owner until the test
/// marks it answered, then end at ready.
const PR_TURN: &str = r#"
if [ -e "$STUB_LOG/answered" ]; then
  echo '{"action":"ready","args":{"text":"The pull request is ready."},"outcomes":[],"why":"The owner answered."}'
else
  echo '{"action":"handoff","args":{"owner":"the maintainer","decision":"Merge now?","text":"Merge now?"},"outcomes":[],"why":"The maintainer decides."}'
fi
"#;

/// A harness command whose stand-in pull request is on the derived branch.
fn command(h: &Harness, args: &[&str]) -> Command {
    let mut c = h.command(args);
    c.env("GH_PR_BRANCH", DERIVED)
        .env_remove("AMPLIHACK_HOME")
        .env_remove("CODEX_HOME");
    c
}

/// `recipe run auto-drive-to-merge` from the task alone.
fn start(h: &Harness) -> Output {
    let task = format!("task_description={TASK}");
    let repo = format!("repo_path={}", h.repo.display());
    let state = format!("autodrive_state_dir={}", h.state.display());
    let args = [
        "recipe",
        "run",
        "auto-drive-to-merge",
        "-c",
        &task,
        "-c",
        &repo,
        "-c",
        &state,
        "-c",
        "no_merge=true",
        "--format",
        "json",
        "-w",
        h.repo.to_str().unwrap(),
        "--no-detach",
    ];
    command(h, &args).output().expect("task-started drive")
}

/// `recipe resume <run_id> --json` with the real recipe runner.
fn resume(h: &Harness, run: &Path) -> Output {
    let id = run.file_name().unwrap().to_str().unwrap();
    command(h, &["recipe", "resume", id, "--json"])
        .env(
            "RECIPE_RUNNER_RS_PATH",
            crate::issue_2539_step_recovery_fixture::real_runner(),
        )
        .output()
        .expect("amplihack recipe resume")
}

/// The owner's answer, through the real `recipe guide`.
fn answer(h: &Harness, text: &str) {
    let mut c = command(h, &["recipe", "guide", PR_URL, "-"]);
    c.stdin(Stdio::piped());
    let mut child = c.spawn().unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(text.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{}", describe(&out));
}

fn read_json(path: &Path) -> Value {
    let raw = fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&raw).unwrap()
}

fn drive_run_dir(h: &Harness) -> PathBuf {
    let found: Vec<PathBuf> = fs::read_dir(h.work.join("runs"))
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.join("run.json").is_file()
                && read_json(&p.join("run.json"))["recipe"] == "auto-drive-to-merge"
        })
        .collect();
    assert_eq!(found.len(), 1, "one drive run folder: {found:?}");
    found.into_iter().next().unwrap()
}

fn pr_creates(h: &Harness) -> Vec<String> {
    h.calls()
        .into_iter()
        .filter(|c| c.starts_with("pr create"))
        .collect()
}

fn build_loops(h: &Harness) -> usize {
    inputs(h)
        .iter()
        .filter(|l| l["goal"] == "autodrive_build_goal.sh")
        .count()
}

#[test]
fn a_resumed_task_started_drive_goes_on_with_its_pull_request_and_opens_no_second_one() {
    let h = task_harness(false);
    h.policy(&format!("{BUILD_WORK}\n{POLICY}"));
    fs::write(h.base.join("pr-turn.sh"), PR_TURN).unwrap();
    // The build's preflight finds the pull request only when the run names it.
    fs::write(h.base.join("named-only"), "").unwrap();

    let out = start(&h);
    assert_eq!(
        out.status.code(),
        Some(super::fixture::PAUSED),
        "{}",
        describe(&out)
    );
    let creates = pr_creates(&h);
    assert_eq!(creates.len(), 1, "{:?}", h.calls());
    assert!(creates[0].contains(DERIVED), "{creates:?}");
    assert_eq!(build_loops(&h), 1, "{:?}", inputs(&h));
    let run = drive_run_dir(&h);
    let record = read_json(&run.join("await.json"));
    assert_eq!(record["event"]["kind"], "question", "{record}");
    assert_eq!(record["target"], PR_URL, "{record}");

    // The owner answers, and the paused run is resumed.
    answer(&h, "Leave it open; the maintainer merges.");
    fs::write(h.base.join("answered"), "").unwrap();
    let o = resume(&h, &run);
    assert!(o.status.success(), "{}", describe(&o));
    assert_eq!(h.loop_end()["end"], "ready", "{}", h.loop_end());

    assert_eq!(
        pr_creates(&h).len(),
        1,
        "no second pr create: {:?}",
        h.calls()
    );
    assert_eq!(build_loops(&h), 1, "no second build: {:?}", inputs(&h));
    assert!(!run.join("await.json").exists());
}
