//! #3427: a build that delivered nothing ends as failed, and its end record
//! lists the work it left; a build that delivered ends as before.
//!
//! Each test runs a build whole, through the real binary and the pinned
//! runner, with the #3129 build-loop harness: a private `HOME`, a temporary
//! work root, a bare origin, a stand-in `gh` and a stand-in turn agent. The
//! child environment is cleared, so `AMPLIHACK_HOME` and `CODEX_HOME` reach
//! it only as the harness sets them (its own bundle copy, and none).
//!
//! The `smart_orchestrator_*` tests run smart-orchestrator whole, the route
//! the #3427 incident took; the others run default-workflow directly.
//!
//! Results are read from the run's end record (`run.json`), the final log
//! pointer line, the build report's fields, the exit status and git, never
//! from message wording. Nothing sleeps, polls or times out.

#![cfg(target_os = "linux")]

use crate::issue_3129_build_loop::run_level::{POLICY, prepare};
use crate::issue_3129_goal_loop::support::{Harness, PR_BRANCH, describe, git};
use serde_json::{Value, json};
use std::fs;
use std::path::PathBuf;
use std::process::Output;

const ORIGIN: &str = "https://github.com/o/r.git";
const TITLE: &str = "Build the widget";
const BODY: &str = "Builds the widget.\n\nFixes #463\n";

/// Every turn's agent fails before it decides, with evidence the runner
/// classes as environmental and not retryable. The second identical failure
/// arms the loop's owner wait. From the second turn on, the run's own folder
/// holds a plain file where that wait makes its wake folder, so the wait
/// cannot be armed and the loop hands the question off (its own fallback),
/// which ends the loop without a timer.
const ALWAYS_ENVIRONMENTAL: &str = r#"
if [ "${TURN##*/}" != 001 ]; then
  run_dir="$(dirname "$(dirname "${TURN%/turns/*}")")"
  [ -e "$run_dir/guidance-wake" ] || : > "$run_dir/guidance-wake"
fi
echo "API Error: 401 authentication_error" >&2
exit 1
"#;

/// The agent stages a change in the run's worktree, commits nothing and
/// hands the build off.
const STAGE_AND_HAND_OFF: &str = r#"
wt="$(jq -r '.goal.run.worktree.path // empty' "$TURN/reading.json")"
cd "$wt" || exit 1
printf 'a new file\n' > staged-new.txt
printf 'line four\n' >> widget.txt
git add staged-new.txt widget.txt
jq -cn '{action:"handoff",args:{owner:"the operator who started this run",decision:"whether to keep the staged change",
  text:"The change is staged and not committed."},outcomes:[],why:"I need the owner to decide."}'
"#;

/// The agent finds nothing to change and ends the build.
const NOTHING_TO_DO: &str = r#"
echo '{"action":"ready","args":{"text":"Nothing needed changing."},"outcomes":[],"why":"The task needs no change."}'
"#;

/// The agent commits a change, pushes its branch, opens no pull request and
/// ends the build as though nothing needed changing.
const COMMIT_PUSH_AND_CALL_IT_A_NO_OP: &str = r#"
wt="$(jq -r '.goal.run.worktree.path // empty' "$TURN/reading.json")"
cd "$wt" || exit 1
printf 'line four\n' >> widget.txt
git commit -qam "pushed with no pull request" || exit 1
git push -q origin HEAD >&2 || exit 1
echo '{"action":"ready","args":{"text":"Nothing needed changing."},"outcomes":[],"why":"The task needs no change."}'
"#;

struct Ended {
    h: Harness,
    out: Output,
    pointer: Value,
    report: Value,
    build_report: Value,
}

/// The last final log pointer line on stderr for `recipe`.
fn final_pointer(out: &Output, recipe: &str) -> Value {
    String::from_utf8_lossy(&out.stderr)
        .lines()
        .filter_map(|l| {
            l.split_once("amplihack.recipe.log_pointer ")
                .map(|(_, j)| j)
        })
        .filter_map(|j| serde_json::from_str::<Value>(j).ok())
        .rfind(|v| v["event"] == "final" && v["recipe_name"] == recipe)
        .unwrap_or_else(|| panic!("no final pointer for {recipe}: {}", describe(out)))
}

/// The `build-report` step's output, from the run's JSON result.
fn build_report_of(result: &Value) -> Value {
    result["step_results"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|s| s["step_id"] == "build-report")
        .filter_map(|s| s["output"].as_str())
        .filter_map(|o| serde_json::from_str::<Value>(o.trim()).ok())
        .next_back()
        .unwrap_or(Value::Null)
}

/// Runs `recipe` on the PR branch with the harness's task text and `extra`
/// context, and reads what the run left.
fn build(h: Harness, recipe: &str, extra: &[&str]) -> Ended {
    fs::write(h.base.join("title.txt"), TITLE).unwrap();
    fs::write(h.base.join("body.txt"), BODY).unwrap();
    let task = format!("task_description=Build the widget.\n\nPR title: {TITLE}\n\n{BODY}");
    let repo = format!("repo_path={}", h.repo.display());
    let branch = format!("existing_branch={PR_BRANCH}");
    let mut args: Vec<&str> = vec![
        "recipe", "run", recipe, "-c", &task, "-c", &repo, "-c", &branch,
    ];
    for kv in extra {
        args.push("-c");
        args.push(kv);
    }
    let w = h.repo.to_str().unwrap().to_owned();
    args.extend_from_slice(&["--format", "json", "-w", &w, "--no-detach"]);
    let glob = format!("{}/work/runs/*/build-goal/build.*", h.base.display());
    let out = h
        .command(&args)
        .env("STUB_STATE_GLOB", glob)
        .env_remove("CODEX_HOME")
        .output()
        .expect("amplihack recipe run");
    let result: Value = serde_json::from_slice(&out.stdout).unwrap_or(Value::Null);
    let pointer = final_pointer(&out, recipe);
    let run_dir = PathBuf::from(
        pointer["run_dir"]
            .as_str()
            .unwrap_or_else(|| panic!("no run_dir in {pointer}")),
    );
    let report: Value = serde_json::from_str(
        &fs::read_to_string(run_dir.join("run.json"))
            .unwrap_or_else(|e| panic!("run.json: {e}\n{}", describe(&out))),
    )
    .unwrap();
    let build_report = build_report_of(&result);
    Ended {
        h,
        out,
        pointer,
        report,
        build_report,
    }
}

fn paths(v: &Value) -> Vec<String> {
    let mut p: Vec<String> = v
        .as_array()
        .unwrap_or_else(|| panic!("not a list: {v}"))
        .iter()
        .map(|s| s.as_str().unwrap_or_default().to_owned())
        .collect();
    p.sort();
    p
}

/// The run's end status, as its reader sees it: the exit status, the end
/// record (`run.json`) and the final log pointer all say failure, with a
/// reason and the record of the work the build left.
fn assert_ended_failed(e: &Ended) {
    assert!(!e.out.status.success(), "{}", describe(&e.out));
    assert_eq!(e.report["outcome"], "failure", "{}", e.report);
    assert!(
        e.report["reason"].as_str().is_some_and(|r| !r.is_empty()),
        "{}",
        e.report
    );
    assert!(e.report["undelivered"].is_object(), "{}", e.report);
    assert_eq!(
        e.report["undelivered"]["delivered"],
        json!(false),
        "{}",
        e.report
    );
    assert_eq!(e.pointer["status"], "failure", "{}", e.pointer);
    assert_eq!(e.pointer["delivery"], "undelivered", "{}", e.pointer);
    assert!(
        e.pointer["reason"].as_str().is_some_and(|r| !r.is_empty()),
        "{}",
        e.pointer
    );
}

/// [`assert_ended_failed`], and the build report (a top-level step of
/// default-workflow) says the build delivered nothing.
fn assert_failed(e: &Ended) {
    assert_ended_failed(e);
    assert_eq!(
        e.build_report["delivered"],
        json!(false),
        "{}",
        e.build_report
    );
}

/// The run's end status says success, with no reason and no record of
/// undelivered work.
fn assert_ended_successful(e: &Ended) {
    assert!(e.out.status.success(), "{}", describe(&e.out));
    assert_eq!(e.report["outcome"], "success", "{}", e.report);
    assert!(e.report.get("undelivered").is_none(), "{}", e.report);
    assert!(e.report.get("reason").is_none(), "{}", e.report);
    assert_eq!(e.pointer["status"], "success", "{}", e.pointer);
    assert!(e.pointer.get("delivery").is_none(), "{}", e.pointer);
}

/// [`assert_ended_successful`], and the build report (a top-level step of
/// default-workflow) says the build delivered.
fn assert_succeeded(e: &Ended) {
    assert_ended_successful(e);
    assert_eq!(
        e.build_report["delivered"],
        json!(true),
        "{}",
        e.build_report
    );
}

fn worktree_of(e: &Ended) -> PathBuf {
    PathBuf::from(
        e.report["undelivered"]["worktree"]
            .as_str()
            .unwrap_or_else(|| panic!("{}", e.report)),
    )
}

#[test]
fn every_turn_failing_on_an_environmental_fault_ends_the_run_failed_with_the_class() {
    let h = prepare(ORIGIN);
    h.policy(ALWAYS_ENVIRONMENTAL);
    let e = build(h, "default-workflow", &[]);
    assert_failed(&e);
    let last = &e.report["undelivered"]["last_turn"];
    assert_eq!(e.report["undelivered"]["end"], "handoff", "{}", e.report);
    assert_eq!(last["class"], "environmental", "{}", e.report);
    assert_eq!(last["retryable"], json!(false), "{}", e.report);
    assert!(
        last["detail"].as_str().is_some_and(|d| !d.is_empty()),
        "{last}"
    );
    assert_eq!(e.build_report["last_turn"], *last, "{}", e.build_report);
    assert!(
        !e.h.calls().iter().any(|c| c.starts_with("pr create")),
        "{:?}",
        e.h.calls()
    );
}

#[test]
fn staged_changes_with_no_pull_request_end_the_run_failed_and_keep_the_files() {
    let h = prepare(ORIGIN);
    h.policy(STAGE_AND_HAND_OFF);
    let e = build(h, "default-workflow", &["allow_no_op=false"]);
    assert_failed(&e);
    let undelivered = &e.report["undelivered"];
    assert_eq!(undelivered["branch"], PR_BRANCH, "{undelivered}");
    assert_eq!(
        paths(&undelivered["staged"]),
        ["staged-new.txt", "widget.txt"],
        "{undelivered}"
    );
    // The work is still there, staged, after the run ended.
    let wt = worktree_of(&e);
    let staged = git(&wt, &["diff", "--cached", "--name-only"]);
    let mut staged: Vec<&str> = staged.lines().collect();
    staged.sort_unstable();
    assert_eq!(staged, ["staged-new.txt", "widget.txt"]);
}

#[test]
fn a_pull_request_closed_before_the_run_is_not_a_delivery() {
    let h = prepare(ORIGIN);
    // The branch already has pull request #7, closed unmerged before this
    // run; this run opens none.
    fs::write(h.gh.join("prior-closed"), "").unwrap();
    fs::write(h.gh.join("closed"), "").unwrap();
    h.policy(STAGE_AND_HAND_OFF);
    let e = build(h, "default-workflow", &["allow_no_op=false"]);
    assert_failed(&e);
    assert_eq!(e.build_report["pr_number"], "7", "{}", e.build_report);
    assert_eq!(e.build_report["pr_state"], "CLOSED", "{}", e.build_report);
    assert_ne!(e.build_report["pr_found_by"], "state", "{}", e.build_report);
    assert_eq!(
        e.build_report["terminal_success"], "false",
        "{}",
        e.build_report
    );
    assert_eq!(
        paths(&e.report["undelivered"]["staged"]),
        ["staged-new.txt", "widget.txt"],
        "{}",
        e.report
    );
    assert!(
        !e.h.calls().iter().any(|c| c.starts_with("pr create")),
        "{:?}",
        e.h.calls()
    );
}

#[test]
fn a_failed_pull_request_lookup_with_no_pull_request_recorded_ends_the_run_failed() {
    let h = prepare(ORIGIN);
    // The loop opens no pull request, so it records none (no pr.json), and
    // the report's lookup by branch fails: no pull request is shown.
    fs::write(h.gh.join("list-fails"), "").unwrap();
    h.policy(STAGE_AND_HAND_OFF);
    let e = build(h, "default-workflow", &["allow_no_op=false"]);
    assert_failed(&e);
    assert_eq!(e.pointer["delivery"], "undelivered", "{}", e.pointer);
    // The failed lookup is in the report's errors and the end record's.
    let errors = &e.report["undelivered"]["errors"];
    assert!(
        errors.as_array().is_some_and(|v| !v.is_empty()),
        "{}",
        e.report
    );
    assert_eq!(*errors, e.build_report["errors"], "{}", e.build_report);
    assert_eq!(
        paths(&e.report["undelivered"]["staged"]),
        ["staged-new.txt", "widget.txt"],
        "{}",
        e.report
    );
}

#[test]
fn a_pull_request_whose_state_cannot_be_read_keeps_the_outcome_and_marks_delivery_unconfirmed() {
    let h = prepare(ORIGIN);
    // The lookup by branch finds pull request #7, but reading its state
    // fails, so the report cannot tell whether it counts.
    fs::write(h.gh.join("prior-closed"), "").unwrap();
    fs::write(h.gh.join("state-read-fails"), "").unwrap();
    h.policy(STAGE_AND_HAND_OFF);
    let e = build(h, "default-workflow", &["allow_no_op=false"]);
    assert_eq!(
        e.build_report["delivered"],
        Value::Null,
        "{}",
        e.build_report
    );
    assert_eq!(e.build_report["pr_number"], "7", "{}", e.build_report);
    assert_eq!(
        e.build_report["pr_state"],
        Value::Null,
        "{}",
        e.build_report
    );
    // The outcome is what it would be without the rule; the pointer's
    // `delivery` field, not the reason's words, marks it unconfirmed.
    assert!(e.out.status.success(), "{}", describe(&e.out));
    assert_eq!(e.report["outcome"], "success", "{}", e.report);
    assert_eq!(e.pointer["status"], "success", "{}", e.pointer);
    assert_eq!(e.pointer["delivery"], "unconfirmed", "{}", e.pointer);
    assert_eq!(e.pointer["reason"], e.report["reason"], "{}", e.pointer);
    let undelivered = &e.report["undelivered"];
    assert_eq!(undelivered["delivered"], Value::Null, "{undelivered}");
    assert!(
        undelivered["errors"]
            .as_array()
            .is_some_and(|v| !v.is_empty()),
        "{undelivered}"
    );
    assert_eq!(
        paths(&undelivered["staged"]),
        ["staged-new.txt", "widget.txt"],
        "{undelivered}"
    );
}

#[test]
fn a_delivered_pull_request_ends_the_run_successful_whatever_the_summary_says() {
    let h = prepare(ORIGIN);
    h.policy(POLICY);
    // Every agent step other than a turn's answers that the goal was not
    // achieved. default-workflow has no summary step after its build loop,
    // so this shows only that those answers do not fail a delivered build;
    // the smart-orchestrator test below shows that a summary answering
    // NOT_ACHIEVED is not read.
    h.default_reply_with_prep_fields(&json!({"status": "NOT_ACHIEVED", "summary": "NOT_ACHIEVED"}));
    let e = build(h, "default-workflow", &[]);
    assert_succeeded(&e);
    assert_eq!(e.build_report["pr_number"], "7", "{}", e.build_report);
}

#[test]
fn an_allowed_no_op_that_changed_nothing_ends_the_run_successful() {
    let h = prepare(ORIGIN);
    h.policy(NOTHING_TO_DO);
    let e = build(h, "default-workflow", &["allow_no_op=true"]);
    assert_succeeded(&e);
    assert_eq!(e.build_report["pr_number"], "", "{}", e.build_report);
    assert!(
        !e.h.calls().iter().any(|c| c.starts_with("pr create")),
        "{:?}",
        e.h.calls()
    );
}

#[test]
fn an_allowed_no_op_that_pushed_a_commit_without_a_pull_request_ends_the_run_failed() {
    let h = prepare(ORIGIN);
    h.policy(COMMIT_PUSH_AND_CALL_IT_A_NO_OP);
    let e = build(h, "default-workflow", &["allow_no_op=true"]);
    assert_failed(&e);
    assert_eq!(e.build_report["delivered"], false, "{}", e.build_report);
    assert_eq!(e.build_report["allow_no_op"], true, "{}", e.build_report);
    // The commit is on the remote, so nothing is listed as unpushed; the run
    // fails because the build committed and no pull request carries it.
    let undelivered = &e.report["undelivered"];
    assert_eq!(undelivered["branch"], PR_BRANCH, "{undelivered}");
    assert_eq!(undelivered["unpushed_commits"], json!([]), "{undelivered}");
    let wt = worktree_of(&e);
    assert_eq!(
        git(&wt, &["log", "-1", "--format=%s"]).trim(),
        "pushed with no pull request"
    );
}

// ── smart-orchestrator, the route the #3427 incident took ────────────────
//
// smart-orchestrator runs the build two recipe calls down:
// smart-execute-routing -> execute-single-round-1-development ->
// default-workflow. The build report (`workflow_result`) has to come back up
// through both before the rule can read it in the top-level context, and
// smart-reflect-loop and smart-validate-summarize run after it. These tests
// run that whole path. The build report is a step of the nested
// default-workflow, so it is not among the top-level step results; the
// tests read the end status and the build's own records instead.

/// What every agent step other than a turn's answers: a one-workstream
/// development task for default-workflow, and a goal that was not achieved.
/// The same reply reaches classify-and-decompose, the reflection steps and
/// `summarize`.
fn smart_reply() -> Value {
    json!({
        "task_type": "Development",
        "goal": "Build the widget.",
        "workstreams": [{"name": "widget", "description": "Build the widget.", "recipe": "default-workflow"}],
        "recommended_workflow": "default-workflow",
        "workflow_reason": "A change on an existing branch.",
        "no_merge": false,
        "goal_status": "NOT_ACHIEVED",
        "status": "NOT_ACHIEVED",
        "summary": "NOT_ACHIEVED"
    })
}

/// Prepares a harness for smart-orchestrator. Its pre-flight requires
/// `recipe-runner-rs` on PATH, and the harness's PATH holds only its own
/// `bin`, so the pinned runner the harness already uses is linked there.
fn prepare_smart() -> Harness {
    let h = prepare(ORIGIN);
    std::os::unix::fs::symlink(
        crate::issue_2539_step_recovery_fixture::real_runner(),
        h.bin.join("recipe-runner-rs"),
    )
    .unwrap();
    h.default_reply_with_prep_fields(&smart_reply());
    h
}

/// The status the runner recorded for `step` inside the sub-recipe whose
/// top-level step is `parent`, from that step's output (one
/// `[status] step-id (duration)` line per step).
fn nested_status(e: &Ended, parent: &str, step: &str) -> Option<String> {
    let result: Value = serde_json::from_slice(&e.out.stdout).ok()?;
    let output = result["step_results"]
        .as_array()?
        .iter()
        .find(|s| s["step_id"] == parent)?["output"]
        .as_str()?
        .to_owned();
    output.lines().find_map(|l| {
        let (status, rest) = l.trim().strip_prefix('[')?.split_once("] ")?;
        (rest.split_whitespace().next()? == step).then(|| status.to_owned())
    })
}

/// The build loop's state folders this run made.
fn build_states(e: &Ended) -> Vec<PathBuf> {
    let runs = e.h.base.join("work").join("runs");
    let mut found = Vec::new();
    for run in fs::read_dir(&runs).into_iter().flatten().flatten() {
        let goal = run.path().join("build-goal");
        for d in fs::read_dir(&goal).into_iter().flatten().flatten() {
            if d.file_name().to_string_lossy().starts_with("build.") {
                found.push(d.path());
            }
        }
    }
    found
}

#[test]
fn smart_orchestrator_with_every_turn_failing_on_an_environmental_fault_ends_failed_with_the_class()
{
    let h = prepare_smart();
    h.policy(ALWAYS_ENVIRONMENTAL);
    let e = build(h, "smart-orchestrator", &[]);
    // The build ran as smart-orchestrator's nested default-workflow.
    assert_eq!(
        nested_status(
            &e,
            "smart-execute-routing",
            "execute-single-round-1-development"
        )
        .as_deref(),
        Some("completed"),
        "{}",
        describe(&e.out)
    );
    // The final status, the end record and the log pointer of the
    // top-level smart-orchestrator run all say failure.
    assert_ended_failed(&e);
    assert_eq!(
        e.pointer["recipe_name"], "smart-orchestrator",
        "{}",
        e.pointer
    );
    assert_eq!(e.report["recipe"], "smart-orchestrator", "{}", e.report);
    assert_eq!(e.pointer["reason"], e.report["reason"], "{}", e.pointer);
    let last = &e.report["undelivered"]["last_turn"];
    assert_eq!(e.report["undelivered"]["end"], "handoff", "{}", e.report);
    assert_eq!(last["class"], "environmental", "{}", e.report);
    assert_eq!(last["retryable"], json!(false), "{}", e.report);
    assert!(
        last["detail"].as_str().is_some_and(|d| !d.is_empty()),
        "{last}"
    );
    assert!(
        !e.h.calls().iter().any(|c| c.starts_with("pr create")),
        "{:?}",
        e.h.calls()
    );
}

#[test]
fn smart_orchestrator_with_a_delivered_pull_request_ends_successful_though_the_summary_says_not_achieved()
 {
    let h = prepare_smart();
    h.policy(POLICY);
    let e = build(h, "smart-orchestrator", &[]);
    // The summary step ran after the build and answered NOT_ACHIEVED
    // (smart_reply); the rule reads the build's record, not that answer.
    assert_eq!(
        nested_status(&e, "smart-validate-summarize", "summarize").as_deref(),
        Some("completed"),
        "{}",
        describe(&e.out)
    );
    assert_ended_successful(&e);
    assert_eq!(
        e.pointer["recipe_name"], "smart-orchestrator",
        "{}",
        e.pointer
    );
    // The build opened its pull request, and its own record holds it.
    let states = build_states(&e);
    assert_eq!(states.len(), 1, "{states:?}");
    let pr: Value =
        serde_json::from_str(&fs::read_to_string(states[0].join("pr.json")).unwrap()).unwrap();
    assert_eq!(pr["number"].to_string().trim_matches('"'), "7", "{pr}");
}
