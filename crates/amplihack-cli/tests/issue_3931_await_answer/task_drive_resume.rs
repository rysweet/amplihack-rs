//! A drive started from a task names no pull request and no branch in its
//! inputs. Its build derives a branch from the task and opens the pull
//! request. When the run pauses on a question after that and is resumed, it
//! goes on with the pull request it opened. Without that, the resumed run
//! builds again, finds its derived branch already holding work, moves to a
//! new free branch name and opens a second pull request there.
//!
//! This runs the real auto-drive-to-merge and auto-drive-light recipes from
//! a task, with the from-task harness: the real composer, build and goal
//! loops, a stand-in agent and gh. The stand-in gh lists a pull request only for its
//! own head branch, as GitHub does, and the build's preflight finds it only
//! when the run names its number. The resumed run uses the real recipe
//! runner. Results are read from the stand-in's call log and the loop
//! records.

#![cfg(target_os = "linux")]

use crate::issue_3129_build_loop::run_level::POLICY;
use crate::issue_3129_goal_loop::from_task::{TASK, inputs, task_harness};
use crate::issue_3129_goal_loop::support::{Harness, PR_URL, describe, git};
use serde_json::Value;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

/// The branch the build derives from the task when no branch is named.
pub(super) const DERIVED: &str = "feat/issue-463-build-the-widget-pr";

/// The build turn's work: commit the change in the build's worktree and push
/// it, as the builder does, before the build policy opens the pull request.
pub(super) const BUILD_WORK: &str = r#"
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
pub(super) const PR_TURN: &str = r#"
if [ -e "$STUB_LOG/answered" ]; then
  echo '{"action":"ready","args":{"text":"The pull request is ready."},"outcomes":[],"why":"The owner answered."}'
else
  echo '{"action":"handoff","args":{"owner":"the maintainer","decision":"Merge now?","text":"Merge now?"},"outcomes":[],"why":"The maintainer decides."}'
fi
"#;

/// A harness command whose stand-in pull request is on `branch`.
fn command(h: &Harness, branch: &str, args: &[&str]) -> Command {
    let mut c = h.command(args);
    c.env("GH_PR_BRANCH", branch)
        .env_remove("AMPLIHACK_HOME")
        .env_remove("CODEX_HOME");
    c
}

/// `recipe run <recipe>` from the task alone.
pub(super) fn start(h: &Harness, recipe: &str, branch: &str) -> Output {
    let task = format!("task_description={TASK}");
    let repo = format!("repo_path={}", h.repo.display());
    let state = format!("autodrive_state_dir={}", h.state.display());
    let args = [
        "recipe",
        "run",
        recipe,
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
    command(h, branch, &args)
        .output()
        .expect("task-started drive")
}

/// `recipe resume <run_id> --json` with the real recipe runner.
pub(super) fn resume(h: &Harness, branch: &str, run: &Path) -> Output {
    let id = run.file_name().unwrap().to_str().unwrap();
    command(h, branch, &["recipe", "resume", id, "--json"])
        .env(
            "RECIPE_RUNNER_RS_PATH",
            crate::issue_2539_step_recovery_fixture::real_runner(),
        )
        .output()
        .expect("amplihack recipe resume")
}

/// The owner's answer, through the real `recipe guide`.
fn answer(h: &Harness, branch: &str, text: &str) {
    let mut c = command(h, branch, &["recipe", "guide", PR_URL, "-"]);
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

pub(super) fn read_json(path: &Path) -> Value {
    let raw = fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&raw).unwrap()
}

pub(super) fn drive_run_dir(h: &Harness, recipe: &str) -> PathBuf {
    let found: Vec<PathBuf> = fs::read_dir(h.work.join("runs"))
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.join("run.json").is_file() && read_json(&p.join("run.json"))["recipe"] == recipe
        })
        .collect();
    assert_eq!(found.len(), 1, "one drive run folder: {found:?}");
    found.into_iter().next().unwrap()
}

pub(super) fn pr_creates(h: &Harness) -> Vec<String> {
    h.calls()
        .into_iter()
        .filter(|c| c.starts_with("pr create"))
        .collect()
}

pub(super) fn build_loops(h: &Harness) -> usize {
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

    let out = start(&h, "auto-drive-to-merge", DERIVED);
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
    let run = drive_run_dir(&h, "auto-drive-to-merge");
    let record = read_json(&run.join("await.json"));
    assert_eq!(record["event"]["kind"], "question", "{record}");
    assert_eq!(record["target"], PR_URL, "{record}");

    // The owner answers, and the paused run is resumed.
    answer(&h, DERIVED, "Leave it open; the maintainer merges.");
    fs::write(h.base.join("answered"), "").unwrap();
    let o = resume(&h, DERIVED, &run);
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

/// The branch a light build derives from the task.
pub(super) const QUICK: &str = "quick/issue-0-build-the-widget-pr";

/// A light build's own agent steps, from the state they find. In a quick/
/// worktree with nothing changed, the implementation writes the change; with
/// the change made, the QA judgement answers. Elsewhere, a pushed quick/
/// branch with no pull request gets one, as the open step does; otherwise
/// the resolve step reports the pull request on the run's branch.
pub(super) const LIGHT_REPLY: &str = r#"
inv="$(printf '%s\n' "$input" "$@" | sed -n 's/^Runner-captured invocation: //p' | sed -n 1p)"
br="$(git symbolic-ref -q --short HEAD 2>/dev/null || true)"
case "$br" in
  quick/*)
    if [ -z "$(git status --porcelain --untracked-files=all)" ]; then
      echo built > widget-built.txt; echo "Wrote widget-built.txt."
    else
      echo '{"qa_judgement":"not_user_facing","qa_judgement_notes":"Only widget-built.txt changes.","qa_handoff":null}'
    fi ;;
  *)
    new=""
    for b in $(git --git-dir="$GH_ORIGIN" for-each-ref --format='%(refname:short)' refs/heads/quick/); do
      [ -e "$STUB_LOG/opened-${b//\//_}" ] || new="$b"
    done
    if [ -n "$new" ]; then
      : > "$STUB_LOG/opened-${new//\//_}"
      gh pr create --base main --head "$new" --title "Build the widget" --body "Builds the widget."
    else
      o() { git --git-dir="$GH_ORIGIN" "$@"; }
      h="$(o rev-parse "refs/heads/$GH_PR_BRANCH")"; b="$(o rev-parse refs/heads/main)"; m="$(o merge-base "$h" "$b")"
      wt=$(git -C "$STUB_REPO" worktree list --porcelain | awk -v b="refs/heads/$GH_PR_BRANCH" '
        /^worktree / {p=substr($0,10)} $0 == "branch " b {print p}')
      [ -n "$inv" ] || inv="{}"
      printf "%s" "$inv" | jq -c --arg h "$h" --arg b "$b" --arg m "$m" --arg br "$GH_PR_BRANCH" \
        --arg wt "$wt" --arg dir "$STUB_STATE_DIR" '
        {should_run:"true", pr:"7", pr_url:"https://github.com/o/r/pull/7", pr_state:"OPEN", branch:$br,
         head_sha:$h, is_cross_repository:false, base_branch:"main", base_sha:$b, state_dir:$dir, repo:$wt,
         merged_before_run:false, entry_evidence:"gh pr view 7 reads OPEN", blockers:[], attempts:[],
         binding:{run_id:.run_id, round_id:"entry", platform:"github", host:"github.com", repository:"o/r",
           source_repository:"o/r", pr_number:7, pr_url:"https://github.com/o/r/pull/7", head_branch:$br,
           base_branch:"main", head_sha:$h, base_sha:$b, merge_base_sha:$m,
           policy_provenance:(.policy_provenance // "unbound")}}'
    fi ;;
esac
"#;

fn quick_branches(h: &Harness) -> usize {
    git(
        &h.origin,
        &["for-each-ref", "--format=%(refname)", "refs/heads/quick/"],
    )
    .lines()
    .count()
}

#[test]
fn a_resumed_task_started_light_drive_goes_on_with_its_pull_request_and_opens_no_second_one() {
    let h = task_harness(false);
    fs::write(h.base.join("pr-turn.sh"), PR_TURN).unwrap();
    fs::write(h.base.join("light-reply.sh"), LIGHT_REPLY).unwrap();
    // The light build commits in its own step, with the repository's identity.
    git(&h.repo, &["config", "user.name", "Test"]);
    git(&h.repo, &["config", "user.email", "test@example.com"]);

    let out = start(&h, "auto-drive-light", QUICK);
    assert_eq!(
        out.status.code(),
        Some(super::fixture::PAUSED),
        "{}",
        describe(&out)
    );
    let creates = pr_creates(&h);
    assert_eq!(creates.len(), 1, "{:?}", h.calls());
    assert!(creates[0].contains(QUICK), "{creates:?}");
    assert_eq!(quick_branches(&h), 1);
    let run = drive_run_dir(&h, "auto-drive-light");
    let record = read_json(&run.join("await.json"));
    assert_eq!(record["event"]["kind"], "question", "{record}");
    assert_eq!(record["target"], PR_URL, "{record}");

    answer(&h, QUICK, "Leave it open; the maintainer merges.");
    fs::write(h.base.join("answered"), "").unwrap();
    let o = resume(&h, QUICK, &run);
    assert!(o.status.success(), "{}", describe(&o));
    assert_eq!(h.loop_end()["end"], "ready", "{}", h.loop_end());

    assert_eq!(
        pr_creates(&h).len(),
        1,
        "no second pr create: {:?}",
        h.calls()
    );
    assert_eq!(quick_branches(&h), 1, "no second quick/ branch");
    assert!(!run.join("await.json").exists());
}

pub(super) fn merge_loops(h: &Harness) -> usize {
    inputs(h)
        .iter()
        .filter(|l| l["goal"] == "autodrive_pr_goal.sh")
        .count()
}

/// A task-started run pauses on a question, and its owner closes the pull
/// request by hand instead of answering. The close wakes the run, and the
/// resumed run reads the pull request closed before any agent step: it
/// closes the run as closed, runs no build or goal-loop turn and opens no
/// second pull request.
fn closed_by_hand(h: &Harness, recipe: &str, branch: &str) {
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
    let record = read_json(&run.join("await.json"));
    assert_eq!(record["event"]["kind"], "question", "{record}");
    assert_eq!(record["event"]["params"]["pr_end"], PR_URL, "{record}");

    fs::write(h.gh.join("closed"), "").unwrap();
    let o = resume(h, branch, &run);
    // A closed pull request is not a completed drive (#2663).
    assert_eq!(o.status.code(), Some(1), "{}", describe(&o));
    let first: Value = serde_json::from_slice(o.stdout.split(|b| *b == b'\n').next().unwrap())
        .unwrap_or_else(|e| panic!("{e}: {}", describe(&o)));
    assert_eq!(first["event"], "occurred", "{first}");

    assert_eq!(
        pr_creates(h).len(),
        1,
        "no second pr create: {:?}",
        h.calls()
    );
    assert_eq!(merge_loops(h), 1, "no goal-loop turn: {:?}", inputs(h));
    assert_eq!(read_json(&run.join("run.json"))["outcome"], "closed");
    assert!(!run.join("await.json").exists());
    // The earlier attempt's loop-end.json says handoff; the report gives
    // this run's closed exit.
    assert_eq!(h.loop_end()["end"], "handoff", "{}", h.loop_end());
    let stdout = String::from_utf8_lossy(&o.stdout);
    assert_eq!(super::dead_drive_closed::summary_end(&stdout), "closed");
}

#[test]
fn a_resumed_task_started_drive_whose_pull_request_was_closed_ends_closed() {
    let h = task_harness(false);
    h.policy(&format!("{BUILD_WORK}\n{POLICY}"));
    fs::write(h.base.join("pr-turn.sh"), PR_TURN).unwrap();
    fs::write(h.base.join("named-only"), "").unwrap();
    closed_by_hand(&h, "auto-drive-to-merge", DERIVED);
    assert_eq!(build_loops(&h), 1, "no second build: {:?}", inputs(&h));
}

#[test]
fn a_resumed_task_started_light_drive_whose_pull_request_was_closed_ends_closed() {
    let h = task_harness(false);
    fs::write(h.base.join("pr-turn.sh"), PR_TURN).unwrap();
    fs::write(h.base.join("light-reply.sh"), LIGHT_REPLY).unwrap();
    git(&h.repo, &["config", "user.name", "Test"]);
    git(&h.repo, &["config", "user.email", "test@example.com"]);
    closed_by_hand(&h, "auto-drive-light", QUICK);
}
