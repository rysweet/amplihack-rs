//! #3644: the outputs of workflow-prep that later steps read keep their keys
//! and their shapes.
//!
//! The shipped `workflow-prep` runs whole, unchanged, as a `type: recipe`
//! child of a probe parent written to the test's own folder. The real
//! `amplihack` binary and the pinned runner run it, with PR 1's harness: a
//! stand-in agent and a stand-in gh in front of the harness's own gh (prep's
//! wrapper, which answers the issue read and the claim lookup). After the
//! child, one bash probe step of the parent reports, for each key later
//! steps read, whether the runner exports `RECIPE_VAR_<key>`, the value's
//! length in bytes, and whether any nested `RECIPE_VAR_<key>__*` name exists.
//! The runner writes nested names for a value that is one JSON object, so
//! their absence is what marks a value as a string.
//!
//! The stand-in agent gives every agent step the same reply. In the first
//! test it is written as a real agent writes one: a line of prose, then one
//! fenced `json` block at the end. The block holds the fields of step-02's
//! schema, and `codebase_analysis` and `final_requirements` as plain text
//! that is not JSON. A step that parses JSON reads the block; any other step
//! keeps the whole reply as text. In the second test the reply is prose with
//! no JSON block, so no step can read a field from it, and the analysis and
//! the final requirements must still reach later steps as text. The tests
//! name no step of workflow-prep, so they hold for any arrangement of that
//! recipe's steps that keeps the outputs. Assertions are on what the probe
//! reports, never on wording. No sleeps, timers or retries.

#![cfg(target_os = "linux")]

use crate::issue_3129_build_loop::prep::WRAPPER;
use crate::issue_3129_goal_loop::support::{Harness, describe, git};
use crate::support::exec_stub::write_executable;
use serde_json::{Value, json};
use std::fs;

/// The probe step's id in the parent. The only step the test reads.
const PROBE: &str = "probe-prep-outputs";

/// The keys workflow-prep writes that later steps and recipes read.
const KEYS: [&str; 7] = [
    "clarified_requirements",
    "codebase_analysis",
    "final_requirements",
    "remote_host_type",
    "issue_creation",
    "issue_number",
    "issue_claim_check",
];

/// The parent: workflow-prep as a child, then the probe. The probe prints one
/// object, `{"<key>": {"set": bool, "bytes": n, "nested": bool}, ...}`.
const PARENT: &str = r#"name: "issue-3644-prep-probe"
description: "runs workflow-prep, then reports each output key's presence and shape"
version: "1.0.0"
context: {}
steps:
  - id: "workflow-prep"
    type: "recipe"
    recipe: "workflow-prep"
  - id: "probe-prep-outputs"
    type: "bash"
    command: |
      set -u
      for k in clarified_requirements codebase_analysis final_requirements remote_host_type issue_creation issue_number issue_claim_check; do
        v="RECIPE_VAR_$k"; set=false; bytes=0; nested=false
        if [ -n "${!v+set}" ]; then set=true; bytes=$(printf '%s' "${!v}" | wc -c | tr -d ' '); fi
        if compgen -v "RECIPE_VAR_${k}__" >/dev/null; then nested=true; fi
        jq -n -c --arg k "$k" --arg set "$set" --arg bytes "$bytes" --arg nested "$nested" \
          '{($k): {set: ($set == "true"), bytes: ($bytes | tonumber), nested: ($nested == "true")}}'
      done | jq -s -c 'add'
    output: "prep_probe"
"#;

/// What the stand-in agent gives every agent step: prose, then the block.
fn agent_reply() -> String {
    let fields = json!({
        "task_summary": "Fold the analysis steps",
        "explicit_requirements": ["keep every output"],
        "acceptance_criteria": ["the outputs are present"],
        "out_of_scope": [],
        "assumptions": [],
        "questions_resolved": [],
        "estimated_complexity": "low",
        "classification": "refactor",
        "requires_api_design": "false",
        "requires_database_design": "false",
        "requires_integration_work": "false",
        "codebase_analysis": "The widget lives in widget.txt.\nNo other file changes.",
        "final_requirements": "Change line two of widget.txt.\nNo ambiguity remained."
    });
    format!("The stand-in read the task and the widget.\n\n```json\n{fields:#}\n```\n")
}

/// A reply with no JSON in it: no step can read a field from it.
const PROSE_REPLY: &str = "The stand-in read the task and the widget.\n\
The widget lives in widget.txt, and line two changes.\n";

/// Runs the probe parent with `reply` as every agent step's answer, and
/// returns the run's output and the probe's report.
fn run_probe(h: &Harness, reply: &str) -> (std::process::Output, Value) {
    // As in prep: origin names the repository by its GitHub URL, and
    // skipFetchAll keeps workflow-prep's fetch off the network.
    git(
        &h.repo,
        &["config", "remote.origin.url", "https://github.com/o/r.git"],
    );
    git(&h.repo, &["config", "remote.origin.skipFetchAll", "true"]);
    fs::rename(h.bin.join("gh"), h.bin.join("gh-harness")).unwrap();
    write_executable(&h.bin.join("gh"), WRAPPER, 0o755);
    fs::write(h.gh.join("claims.json"), "[]").unwrap();
    h.default_reply_text(reply);
    let parent = h.base.join("issue-3644-prep-probe.yaml");
    fs::write(&parent, PARENT).unwrap();

    let task = "task_description=Fold the analysis steps into one. Fixes #463.";
    let repo = format!("repo_path={}", h.repo.display());
    let out = h
        .command(&[
            "recipe",
            "run",
            parent.to_str().unwrap(),
            "-c",
            task,
            "-c",
            &repo,
            "--format",
            "json",
            "-w",
            h.repo.to_str().unwrap(),
            "--no-detach",
        ])
        .output()
        .expect("amplihack recipe run");
    let result: Value = serde_json::from_slice(&out.stdout).unwrap_or(Value::Null);
    let probe = result["step_results"]
        .as_array()
        .and_then(|steps| steps.iter().find(|s| s["step_id"] == PROBE))
        .map(|s| s["output"].clone())
        .unwrap_or(Value::Null);
    // The runner may keep the probe's line as text or read it as JSON.
    let report = match probe {
        Value::String(text) => serde_json::from_str(text.trim()).unwrap_or(Value::Null),
        other => other,
    };
    (out, report)
}

/// The run succeeded and every key later steps read is in the context.
fn assert_every_key_set(out: &std::process::Output, report: &Value) {
    assert!(out.status.success(), "{}", describe(out));
    for key in KEYS {
        assert_eq!(
            report[key]["set"],
            true,
            "{key} is in the context after workflow-prep: {report}\n{}",
            describe(out)
        );
    }
    assert!(
        report["issue_number"]["bytes"].as_u64().unwrap_or(0) > 0,
        "issue_number is not empty: {report}"
    );
}

/// The analysis and the final requirements are text, not objects, and not
/// empty.
fn assert_analysis_and_requirements_are_text(report: &Value) {
    for key in ["codebase_analysis", "final_requirements"] {
        assert_eq!(report[key]["nested"], false, "{key} is a string: {report}");
        assert!(
            report[key]["bytes"].as_u64().unwrap_or(0) > 0,
            "{key} is not empty: {report}"
        );
    }
}

#[test]
fn workflow_prep_gives_every_output_later_steps_read_with_its_key_and_shape() {
    let h = Harness::new();
    let (out, report) = run_probe(&h, &agent_reply());
    assert_every_key_set(&out, &report);
    // step-02's reply stays an object: the runner exposes its fields.
    assert_eq!(
        report["clarified_requirements"]["nested"], true,
        "clarified_requirements is an object: {report}"
    );
    assert_analysis_and_requirements_are_text(&report);
}

#[test]
fn workflow_prep_gives_the_analysis_and_requirements_as_text_when_the_reply_has_no_json() {
    let h = Harness::new();
    let (out, report) = run_probe(&h, PROSE_REPLY);
    assert_every_key_set(&out, &report);
    assert_analysis_and_requirements_are_text(&report);
}
