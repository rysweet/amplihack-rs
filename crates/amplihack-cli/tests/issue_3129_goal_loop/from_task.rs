//! #3613: a fresh task crosses the real build and merge recipe boundaries.
//!
//! The composer, default-workflow, goal loops and hosting actions are real.
//! Agents and gh are stand-ins. A delegating wrapper records loop inputs;
//! assertions inspect those records, readings and hosting calls. The bundle
//! is installed under a private HOME; no caller home overrides are supplied.

#![cfg(target_os = "linux")]

use super::support::{Harness, PR_BRANCH, describe, git};
use crate::issue_3129_build_loop::run_level::{POLICY, prepare};
use crate::support::exec_stub::write_executable;
use serde_json::Value;
use std::fs;
use std::path::Path;
use std::process::Output;

pub(crate) const TASK: &str =
    "Build the widget.\n\nPR title: Build the widget\n\nBuilds the widget.\n\nFixes #463\n";

// Both build discovery agents answer from the stand-in's state. The directive
// agent extends the task as requested by its contract. The same object answers
// workflow-prep's step-02b, which reads two text fields from it. Turn agents choose by
// the goal's available actions, not by matching any production prompt text.
const AGENT: &str = r##"#!/usr/bin/env bash
set -eu
if [ "${1:-}" = --version ]; then echo '2.1.329 (Claude Code)'; exit 0; fi
input="$(cat)"
turn=""
for d in "$STUB_STATE_DIR"/turns/*/ "$STUB_LOG"/work/runs/*/build-goal/build.*/turns/*/; do
  if [ -f "$d/reading.json" ] && [ ! -f "$d/decision.json" ]; then turn="${d%/}"; fi
done
if [ -n "$turn" ]; then
  export TURN="$turn"
  if jq -e '.actions.goal | index("open-pr") != null' "$turn/reading.json" >/dev/null; then
    cp "$turn/reading.json" "$STUB_LOG/build-reading-${turn##*/}.json"
    export GIT_AUTHOR_NAME=Test GIT_AUTHOR_EMAIL=test@example.invalid GIT_COMMITTER_NAME=Test GIT_COMMITTER_EMAIL=test@example.invalid
    . "$STUB_POLICY"
  elif jq -e '.goal.merge_authority.effective == true and .previous == null' "$turn/reading.json" >/dev/null; then
    jq -cn --arg h "$(jq -r '.goal.pr.head' "$turn/reading.json")" \
      '{action:"merge",args:{head:$h},outcomes:[],why:"The required checks passed at the assessed head."}'
  elif [ -f "$STUB_LOG/pr-turn.sh" ]; then
    . "$STUB_LOG/pr-turn.sh"
  else
    echo '{"action":"ready","args":{"text":"The pull request is ready."},"outcomes":[],"why":"This drive ends at ready."}'
  fi
  exit 0
fi
# A light build's own agent steps (implement, QA, open and resolve the pull
# request) answer from `light-reply.sh` when a test supplies one.
if [ -f "$STUB_LOG/light-reply.sh" ]; then . "$STUB_LOG/light-reply.sh"; exit 0; fi
found=false; pr=""; state=NONE; url=""
# With `named-only`, the pull request is found only when the prompt names
# its number or its branch: a run that names neither gives the search nothing
# to find it by. A closed, unmerged pull request does not count as
# found, as the build prompt says.
named() { [ ! -e "$STUB_LOG/named-only" ] || case "$input $*" in *"PR 7 "*|*"$GH_PR_BRANCH"*) ;; *) return 1 ;; esac; }
if [ -e "$GH_STATE/created" ] && [ ! -e "$GH_STATE/closed" ] && named "$@"; then found=true; pr=7; state=OPEN; url=https://github.com/o/r/pull/7; fi
wt=$(git -C "$STUB_REPO" worktree list --porcelain | awk -v b="refs/heads/$GH_PR_BRANCH" '
  /^worktree / {p=substr($0,10)} $0 == "branch " b {print p}')
[ -n "$wt" ] || wt="$STUB_REPO"
if [ "$found" = true ]; then
  jq -cn --arg h "$(git --git-dir="$GH_ORIGIN" rev-parse "refs/heads/$GH_PR_BRANCH")" \
    '{crusty_verdict:"CLEAN",concern_count:0,head_sha:$h,reviewed_head_sha:$h}' \
    > "$STUB_STATE_DIR/crusty-round-001.json"
fi
jq -cn --arg found "$found" --arg pr "$pr" --arg state "$state" --arg url "$url" \
  --arg branch "$GH_PR_BRANCH" --arg head "$(git --git-dir="$GH_ORIGIN" rev-parse "refs/heads/$GH_PR_BRANCH")" \
  --arg base "$(git --git-dir="$GH_ORIGIN" rev-parse refs/heads/main)" --arg repo "$wt" \
  --arg dir "$STUB_STATE_DIR" --rawfile task "$STUB_LOG/task.txt" \
  '{pr_found:$found,pr:$pr,pr_url:$url,pr_state:$state,branch:$branch,head_sha:$head,
    base_branch:"main",base_sha:$base,repo:$repo,state_dir:$dir,merged_before_run:false,
    should_run:"true",blockers:[],attempts:[],
    codebase_analysis:"The stand-in codebase analysis.",final_requirements:"The stand-in final requirements.",
    task_description:($task + "\n[amplihack:no-merge] Build and publish the PR and leave it open. No merge is authorized in default-workflow."),requirements:""}'
"##;

const RECORD_LOOP: &str = r##"#!/usr/bin/env bash
set -eu
goal=""; task=""; prev=""
for a in "$@"; do
  case "$prev" in --goal-tool) goal="$a" ;; --task-file) task="$a" ;; esac
  prev="$a"
done
jq -cn --arg goal "$goal" --rawfile task "$task" \
  --arg no_merge "${RECIPE_VAR_no_merge:-}" --arg dry_run "${RECIPE_VAR_autodrive_dry_run:-}" \
  '{goal:$goal,task:$task,no_merge:$no_merge,dry_run:$dry_run}' >> "$STUB_LOG/loop-inputs.jsonl"
exec bash "$(dirname "$0")/autodrive_goal_loop_real.sh" "$@"
"##;

fn read(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

/// The harness for a task-started drive, not yet run.
pub(crate) fn task_harness(existing: bool) -> Harness {
    let mut h = prepare("https://github.com/o/r.git");
    fs::write(h.repo.join(".git/info/exclude"), "/.claude/runtime/\n").unwrap();
    // Resolve the bundle through the ordinary private HOME installation.
    let installed = h.home.join(".amplihack");
    fs::rename(&h.bundle_root, &installed).unwrap();
    h.bundle_root = installed;
    // Named recipe discovery uses the installed compatibility directory.
    fs::create_dir(h.bundle_root.join(".claude")).unwrap();
    std::os::unix::fs::symlink(
        "../amplifier-bundle/recipes",
        h.bundle_root.join(".claude/recipes"),
    )
    .unwrap();
    fs::write(h.base.join("task.txt"), TASK).unwrap();
    h.policy(POLICY);
    write_executable(&h.bin.join("claude"), AGENT, 0o755);
    let tools = h.bundle_root.join("amplifier-bundle/tools");
    fs::rename(
        tools.join("autodrive_goal_loop.sh"),
        tools.join("autodrive_goal_loop_real.sh"),
    )
    .unwrap();
    write_executable(&tools.join("autodrive_goal_loop.sh"), RECORD_LOOP, 0o755);
    if existing {
        let wt = h.base.join("pr-worktree");
        git(
            &h.repo,
            &["worktree", "add", "-q", wt.to_str().unwrap(), PR_BRANCH],
        );
        fs::write(h.gh.join("created"), "").unwrap();
        h.plant_minor_round(1, &h.initial_head, &[]);
    }
    h
}

fn run(extra: &[&str], existing: bool) -> (Harness, Output) {
    let h = task_harness(existing);
    let task = format!("task_description={TASK}");
    let repo = format!("repo_path={}", h.repo.display());
    let state = format!("autodrive_state_dir={}", h.state.display());
    let branch = format!("existing_branch={PR_BRANCH}");
    let mut args = vec![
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
        &branch,
    ];
    if existing {
        args.extend_from_slice(&["-c", "pr_number=7"]);
    }
    for kv in extra {
        args.extend_from_slice(&["-c", kv]);
    }
    args.extend_from_slice(&[
        "--format",
        "json",
        "-w",
        h.repo.to_str().unwrap(),
        "--no-detach",
    ]);
    let out = h
        .command(&args)
        .env_remove("AMPLIHACK_HOME")
        .env_remove("CODEX_HOME")
        .output()
        .expect("composed task drive");
    (h, out)
}

pub(crate) fn inputs(h: &Harness) -> Vec<Value> {
    fs::read_to_string(h.base.join("loop-inputs.jsonl"))
        .unwrap()
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect()
}

fn assert_build_only(h: &Harness, out: &Output) {
    assert!(out.status.success(), "{}", describe(out));
    let calls = h.calls();
    assert_eq!(
        calls.iter().filter(|c| c.starts_with("pr create")).count(),
        1,
        "{calls:?}"
    );
    assert!(calls.iter().any(|c| c.starts_with("pr ready")), "{calls:?}");
    let reading = read(&h.base.join("build-reading-001.json"));
    let actions = reading["actions"]["goal"].as_array().unwrap();
    assert!(actions.iter().all(|a| a != "merge"), "{reading}");
    let loops = inputs(h);
    assert_eq!(loops.len(), 2, "{loops:?}");
    assert_eq!(loops[0]["goal"], "autodrive_build_goal.sh");
    assert_eq!(loops[0]["no_merge"], "true");
    assert_eq!(loops[1]["goal"], "autodrive_pr_goal.sh");
}

#[test]
fn fresh_task_builds_and_merges_at_the_assessed_head() {
    let (h, out) = run(&["no_merge=false"], false);
    assert_build_only(&h, &out);
    assert_eq!(h.loop_end()["end"], "merged");
    assert_eq!(h.merge_calls().len(), 1);
    let head = h.reading("001")["goal"]["pr"]["head"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(h.merge_calls()[0].contains(&format!("--match-head-commit {head}")));
    assert_eq!(inputs(&h)[1]["no_merge"], "false");
    assert_eq!(inputs(&h)[1]["dry_run"], "false");
}

#[test]
fn fresh_task_no_merge_ends_ready_without_a_merge_call() {
    let (h, out) = run(&["no_merge=true"], false);
    assert_build_only(&h, &out);
    assert_eq!(h.loop_end()["end"], "ready");
    assert!(h.merge_calls().is_empty());
    assert_eq!(inputs(&h)[1]["no_merge"], "true");
}

#[test]
fn fresh_task_dry_run_ends_ready_without_a_merge_call() {
    let (h, out) = run(&["autodrive_dry_run=true"], false);
    assert_build_only(&h, &out);
    assert_eq!(h.loop_end()["end"], "ready");
    assert!(h.merge_calls().is_empty());
    assert_eq!(inputs(&h)[1]["dry_run"], "true");
}

#[test]
fn merge_loop_receives_the_original_task_after_the_build() {
    let (h, out) = run(&[], false);
    assert_build_only(&h, &out);
    assert_eq!(inputs(&h)[1]["task"], TASK);
    assert_eq!(h.loop_end()["end"], "merged");
}

#[test]
fn an_existing_pull_request_skips_the_build_and_still_merges() {
    let (h, out) = run(&[], true);
    assert!(out.status.success(), "{}", describe(&out));
    assert_eq!(h.loop_end()["end"], "merged");
    assert!(!h.calls().iter().any(|c| c.starts_with("pr create")));
    let loops = inputs(&h);
    assert_eq!(loops.len(), 1, "{loops:?}");
    assert_eq!(loops[0]["task"], TASK);
    assert_eq!(h.merge_calls().len(), 1);
}
