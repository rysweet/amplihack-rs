//! #3427: a build that delivered nothing ends as failed, and its end record
//! lists the work it left; a build that delivered ends as before.
//!
//! Each test runs a build whole, through the real binary and the pinned
//! runner, with the #3129 build-loop harness: a private `HOME`, a temporary
//! work root, a bare origin, a stand-in `gh` and a stand-in turn agent. The
//! child environment is cleared, so `AMPLIHACK_HOME` and `CODEX_HOME` reach
//! it only as the harness sets them (its own bundle copy, and none).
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

fn assert_failed(e: &Ended) {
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
    assert!(
        e.pointer["reason"].as_str().is_some_and(|r| !r.is_empty()),
        "{}",
        e.pointer
    );
    assert_eq!(
        e.build_report["delivered"],
        json!(false),
        "{}",
        e.build_report
    );
}

fn assert_succeeded(e: &Ended) {
    assert!(e.out.status.success(), "{}", describe(&e.out));
    assert_eq!(e.report["outcome"], "success", "{}", e.report);
    assert!(e.report.get("undelivered").is_none(), "{}", e.report);
    assert!(e.report.get("reason").is_none(), "{}", e.report);
    assert_eq!(e.pointer["status"], "success", "{}", e.pointer);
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
fn a_failed_pull_request_lookup_keeps_the_outcome_and_records_that_delivery_is_unconfirmed() {
    let h = prepare(ORIGIN);
    // The report's pull request lookup fails, so it cannot tell whether the
    // build delivered.
    fs::write(h.gh.join("list-fails"), "").unwrap();
    h.policy(STAGE_AND_HAND_OFF);
    let e = build(h, "default-workflow", &["allow_no_op=false"]);
    assert_eq!(
        e.build_report["delivered"],
        Value::Null,
        "{}",
        e.build_report
    );
    // The outcome is what it would be without the rule.
    assert!(e.out.status.success(), "{}", describe(&e.out));
    assert_eq!(e.report["outcome"], "success", "{}", e.report);
    assert_eq!(e.pointer["status"], "success", "{}", e.pointer);
    // The end record says that delivery was not shown, and lists the work.
    assert!(
        e.report["reason"].as_str().is_some_and(|r| !r.is_empty()),
        "{}",
        e.report
    );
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
    // achieved; the rule reads the build's record, not these words.
    h.default_reply(&json!({"status": "NOT_ACHIEVED", "summary": "NOT_ACHIEVED"}));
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
