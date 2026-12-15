//! Merge permission and the assessment of a ready decision, through the real
//! goal recipes and pinned runner. Both CLI adapters use controlled agents and
//! stand-in GitHub responses. These tests exercise dispatch and continuation,
//! not model judgment or a live merge. The adapter consumes the authority JSON
//! supplied to the turn, rather than deciding permission from its nested
//! invocation, and applies the assessment step's rule to the reading.
//!
//! #3587: a drive allowed to merge merges the head it assessed as ready, even
//! when every turn answers `ready`; a reading GitHub has not settled makes the
//! next turn read again; `no_merge` and an unmet outcome still end at `ready`.
//! Results are read from the loop's records and the stand-in `gh` calls.

#![cfg(target_os = "linux")]

use super::support::{Harness, PR_BRANCH, describe, git};
use crate::support::exec_stub::write_executable;
use serde_json::{Value, json};
use std::fs;
use std::process::Output;

const MERGE_WHY: &str =
    "This drive permits merging and the conditions are met at the assessed head.";
const SETTLE_WHY: &str = "This drive permits merging and GitHub has not settled mergeability.";

// Each adapter implements its own CLI output protocol. Agent reasoning is a
// controlled policy over the fixture's existing reading. No production prompt
// wording, skill text or evidence-contract text is asserted.
const AGENT: &str = r##"#!/usr/bin/env bash
set -eu
printf '%s\n' "$0 $*" >> "$STUB_LOG/adapter-calls"
case "${1:-}" in
  --version)
    case "${0##*/}" in
      codex) echo 'codex-cli 0.166.0' ;;
      claude) echo '2.1.329 (Claude Code)' ;;
    esac
    exit 0 ;;
  plugin) echo '{"installed":[]}'; exit 0 ;;
esac
last=""; prev=""
for a in "$@"; do
  [ "$prev" != --output-last-message ] || last="$a"
  prev="$a"
done
prompt=$(cat)
answer() {
  local turn="" d authority action record outcomes
  for d in "$STUB_STATE_DIR"/turns/*; do
    [ ! -f "$d/reading.json" ] || turn="$d"
  done
  if [ -z "$turn" ]; then echo '{}'; return; fi
  if [ -f "$turn/decision.json" ]; then
    # The assessment step's rule, applied to the reading and the decision.
    cp "$turn/decision.json" "$turn/before-assessment.json"
    echo assessed >> "$STUB_LOG/assessments"
    [ "$CASE" != assessment-fails ] || return 1
    met='
      .goal as $g |
      $g.merge_authority.effective == true and
      $g.checks.state == "passed" and $g.checks.error == null and
      $g.repo.clean == true and
      any($g.reviews.crusty[]?; .reviewed_head == $g.pr.head and .concerns == 0) and
      all(.outcomes[]?; .status == "met" or .status == "rejected") and
      all($d[0].outcomes[]?; .status == "met" or .status == "rejected")'
    if jq -e --slurpfile d "$turn/decision.json" "$met and \$g.pr.merge_state == \"CLEAN\"" \
        "$turn/reading.json" >/dev/null 2>&1; then
      jq --arg why "$MERGE_WHY" --arg head "$(jq -r '.goal.pr.head' "$turn/reading.json")" \
        '.action="merge" | .args.head=$head | .why=$why' "$turn/decision.json" > "$turn/assessed.json"
      mv "$turn/assessed.json" "$turn/decision.json"
    elif jq -e --slurpfile d "$turn/decision.json" "$met and (\$g.pr.merge_state == \"UNKNOWN\" or \$g.pr.merge_state == null)" \
        "$turn/reading.json" >/dev/null 2>&1; then
      jq --arg why "$SETTLE_WHY" '.action="continue" | .why=$why' "$turn/decision.json" > "$turn/assessed.json"
      mv "$turn/assessed.json" "$turn/decision.json"
    fi
    echo '{}'
    return
  fi
  # A JSON value supplied by the production authority-reading step. The rest
  # of the rendered prompt is opaque to this controlled adapter, apart from the
  # runner's own record path, whose file is copied as the turn run's record.
  authority=$(printf '%s\n' "$prompt" | jq -Rr 'fromjson? | objects | select(has("effective")) | .effective')
  printf '%s\n' "$authority" > "$turn/supplied-authority"
  record=$(printf '%s\n' "$prompt" | sed -n 's/^Invocation record: //p' | tail -n 1)
  [ -z "$record" ] || cp "$record" "$turn/turn-invocation.json" 2>/dev/null || :
  action=ready
  if [ "$authority" = true ] && [ "$CASE" = merge ]; then action=merge; fi
  outcomes='[]'
  [ "$CASE" != outcome-unmet ] || outcomes='[{"name":"scenario run","status":"unmet","evidence":"not run yet"}]'
  jq -n --arg action "$action" --arg head "$(jq -r '.goal.pr.head' "$turn/reading.json")" --argjson o "$outcomes" \
    '{action:$action,args:{head:$head,text:"The pull request is ready."},outcomes:$o,why:"Controlled turn decision."}'
  case "$CASE" in
    unreadable) printf '{' > "$turn/reading.json" ;;
    partial) jq 'del(.goal.checks,.goal.reviews)' "$turn/reading.json" > "$turn/partial.json"
             mv "$turn/partial.json" "$turn/reading.json" ;;
    missing-authority) jq 'del(.goal.merge_authority)' "$turn/reading.json" > "$turn/partial.json"
             mv "$turn/partial.json" "$turn/reading.json" ;;
    other-goal) jq '.actions.goal=["poke"]' "$turn/reading.json" > "$turn/partial.json"
             mv "$turn/partial.json" "$turn/reading.json" ;;
  esac
}
if [ -n "$last" ]; then answer > "$last"; else answer; fi
"##;

fn drive(adapter: &str, case: &str, extra: &[&str]) -> (Harness, Output) {
    let mut h = Harness::new();
    // Launcher session records are runtime data, not fixture source changes.
    fs::write(h.repo.join(".git/info/exclude"), "/.claude/runtime/\n").unwrap();
    // Readiness requires the PR's linked worktree, just as a real drive does.
    git(&h.repo, &["checkout", "-q", "main"]);
    let worktree = h.base.join("pr-worktree");
    git(
        &h.repo,
        &[
            "worktree",
            "add",
            "-q",
            worktree.to_str().unwrap(),
            PR_BRANCH,
        ],
    );
    h.repo = worktree;
    h.plant_minor_round(1, &h.initial_head, &[]);
    for name in ["claude", "codex"] {
        write_executable(&h.bin.join(name), AGENT, 0o755);
    }
    write_executable(
        &h.bin.join("codex-code-mode-host"),
        "#!/bin/sh\nexit 0\n",
        0o755,
    );
    if case == "pending" {
        h.set_checks("build\tpending\t0\thttps://example.invalid\n");
    }
    if case == "unsettled" {
        h.unsettled_on_turn("001");
    }
    let mut args = vec!["no_merge=false"];
    args.extend_from_slice(extra);
    let mut command = h.drive_command("auto-drive-to-merge", &args);
    command
        .env("AMPLIHACK_AGENT_BINARY", adapter)
        .env("CASE", case)
        .env("MERGE_WHY", MERGE_WHY)
        .env("SETTLE_WHY", SETTLE_WHY)
        .env_remove("CODEX_HOME")
        .env("AMPLIHACK_CODEX_BINARY_PATH", h.bin.join("codex"));
    let out = command.output().unwrap();
    let report = Harness::outcome(&out);
    let merging_off = extra.contains(&"no_merge=true") || extra.contains(&"autodrive_dry_run=true");
    let expects_merge = !merging_off && ["merge", "ready", "unsettled"].contains(&case);
    let expected_reason = if expects_merge || merging_off {
        "completed"
    } else {
        // An intentional ready from a merge-authorized run is a handoff.
        "handoff"
    };
    let diagnostic = || {
        let mut details = describe(&out);
        details.push_str(&format!(
            "\nworktree status: {}",
            git(&h.repo, &["status", "--porcelain"])
        ));
        details.push_str(&format!("\nturns: {:?}", h.turns()));
        let mut names = vec!["adapter-calls".to_owned(), "assessments".to_owned()];
        // Every turn's records, so that a failed turn the loop ran past is
        // reported with its own log and result.
        for turn in h.turns() {
            for file in [
                "reading.json",
                "decision.json",
                "before-assessment.json",
                "result.json",
                "turn.log",
            ] {
                names.push(format!("state/turns/{turn}/{file}"));
            }
        }
        names.push("state/loop-end.json".to_owned());
        for name in names {
            if let Ok(text) = fs::read_to_string(h.base.join(&name)) {
                details.push_str(&format!("\n{name}: {text}"));
            }
        }
        details
    };
    // The loop's own records exist before any value in them is checked, so a
    // drive that did not produce them reports its diagnostics, not NotFound.
    //
    // `command.output()` above returns only after the drive has ended, so a
    // missing record comes from the drive's own turns, not from the test
    // reading early. Under heavy load (#3914 item 3) turn 001's run failed
    // its runner capability probe on a ten-second limit before any step,
    // and turn 002 ended the drive. That probe now waits until the run is
    // stopped (`issue_3914_runner_probe`); this check keeps any other failed
    // turn reported with its records.
    for record in [
        h.state.join("turns/001/decision.json"),
        h.state.join("loop-end.json"),
    ] {
        assert!(
            record.is_file(),
            "{adapter}, {case}: the drive wrote no {}: {}",
            record.display(),
            diagnostic()
        );
    }
    assert_eq!(
        report["stop_reason"],
        expected_reason,
        "{adapter}, {case}: {}",
        diagnostic()
    );
    assert_eq!(
        out.status.success(),
        expected_reason == "completed",
        "{adapter}, {case}: {}",
        diagnostic()
    );
    (h, out)
}

fn turn_file(h: &Harness, turn: &str, name: &str) -> Value {
    serde_json::from_slice(&fs::read(h.state.join("turns").join(turn).join(name)).unwrap()).unwrap()
}

fn decision(h: &Harness, turn: &str) -> Value {
    turn_file(h, turn, "decision.json")
}

/// The nested turn run's own captured invocation, as the turn's agent found it.
/// It agrees with the drive's merge authority and is not the drive's record.
fn assert_turn_record(h: &Harness, turn: &str, no_merge: bool, label: &str) {
    let record = turn_file(h, turn, "turn-invocation.json");
    assert_eq!(record["no_merge"], no_merge, "{label}: {record}");
    assert_eq!(record["dry_run"], false, "{label}: {record}");
    let action = if no_merge {
        "verify_readiness"
    } else {
        "merge"
    };
    assert_eq!(record["requested_action"], action, "{label}: {record}");
    assert_ne!(
        record["run_id"],
        h.loop_end()["run_id"],
        "{label}: {record}"
    );
}

/// The one merge call, at `head` and no other.
fn assert_merged_at(h: &Harness, head: &str, label: &str) {
    let calls = h.merge_calls();
    assert_eq!(calls.len(), 1, "{label}: {calls:?}");
    assert!(
        calls[0].contains(&format!("--match-head-commit {head}")),
        "{label}: {calls:?}"
    );
    assert_eq!(h.loop_end()["end"], "merged", "{label}");
}

#[test]
fn authorized_merge_turn_merges_without_assessment_through_both_adapters() {
    for adapter in ["claude", "codex"] {
        let (h, _) = drive(adapter, "merge", &[]);
        assert_eq!(decision(&h, "001")["action"], "merge", "{adapter}");
        assert_eq!(h.turns(), ["001"], "{adapter}");
        assert_merged_at(
            &h,
            h.reading("001")["goal"]["pr"]["head"].as_str().unwrap(),
            adapter,
        );
        assert!(!h.base.join("assessments").exists(), "{adapter}");
    }
}

#[test]
fn an_assessed_ready_is_merged_at_the_assessed_head_through_both_adapters() {
    for adapter in ["claude", "codex"] {
        let (h, _) = drive(adapter, "ready", &[]);
        let head = h.reading("001")["goal"]["pr"]["head"]
            .as_str()
            .unwrap()
            .to_owned();
        let before = turn_file(&h, "001", "before-assessment.json");
        assert_eq!(before["action"], "ready", "{adapter}");
        let d = decision(&h, "001");
        let mut expected = before;
        expected["action"] = json!("merge");
        expected["args"]["head"] = json!(head);
        expected["why"] = json!(MERGE_WHY);
        assert_eq!(
            d, expected,
            "only action, head and reason change: {adapter}"
        );
        assert_eq!(h.turns(), ["001"], "{adapter}");
        assert_eq!(h.result("001")["outcome"], "merged", "{adapter}");
        assert_merged_at(&h, &head, adapter);
        assert_turn_record(&h, "001", false, adapter);
    }
}

#[test]
fn an_unsettled_reading_reads_again_and_then_merges_through_both_adapters() {
    for adapter in ["claude", "codex"] {
        let (h, _) = drive(adapter, "unsettled", &[]);
        assert_eq!(
            h.reading("001")["goal"]["pr"]["mergeable"],
            "UNKNOWN",
            "{adapter}"
        );
        assert_eq!(
            turn_file(&h, "001", "before-assessment.json")["action"],
            "ready"
        );
        assert_eq!(decision(&h, "001")["action"], "continue", "{adapter}");
        assert_eq!(h.result("001")["outcome"], "continued", "{adapter}");
        assert_eq!(
            h.reading("002")["goal"]["pr"]["mergeable"],
            "MERGEABLE",
            "{adapter}"
        );
        assert_eq!(
            turn_file(&h, "002", "before-assessment.json")["action"],
            "ready"
        );
        let head = h.reading("002")["goal"]["pr"]["head"]
            .as_str()
            .unwrap()
            .to_owned();
        let d = decision(&h, "002");
        assert_eq!(d["action"], "merge", "{adapter}: {d}");
        assert_eq!(d["args"]["head"], head, "{adapter}: {d}");
        assert_eq!(h.turns(), ["001", "002"], "{adapter}");
        assert_merged_at(&h, &head, adapter);
        assert_turn_record(&h, "002", false, adapter);
    }
}

#[test]
fn no_merge_keeps_the_ready_end_without_a_merge_through_both_adapters() {
    for adapter in ["claude", "codex"] {
        let (h, _) = drive(adapter, "ready", &["no_merge=true"]);
        assert_eq!(decision(&h, "001")["action"], "ready", "{adapter}");
        assert_eq!(h.turns(), ["001"], "{adapter}");
        assert!(h.merge_calls().is_empty(), "{adapter}");
        assert_eq!(h.loop_end()["end"], "ready", "{adapter}");
        assert!(!h.base.join("assessments").exists(), "{adapter}");
        assert_turn_record(&h, "001", true, adapter);
    }
}

#[test]
fn an_unmet_required_outcome_gets_no_merge_through_both_adapters() {
    for adapter in ["claude", "codex"] {
        let (h, _) = drive(adapter, "outcome-unmet", &[]);
        assert_eq!(
            turn_file(&h, "001", "before-assessment.json"),
            decision(&h, "001"),
            "{adapter}"
        );
        assert_eq!(decision(&h, "001")["action"], "ready", "{adapter}");
        assert_eq!(h.turns(), ["001"], "{adapter}");
        assert!(h.merge_calls().is_empty(), "{adapter}");
        assert_eq!(h.loop_end()["end"], "ready", "{adapter}");
    }
}

#[test]
fn unreadable_or_partial_readings_and_failed_assessments_preserve_ready() {
    for adapter in ["claude", "codex"] {
        for case in [
            "unreadable",
            "partial",
            "missing-authority",
            "assessment-fails",
        ] {
            let (h, _) = drive(adapter, case, &[]);
            assert_eq!(decision(&h, "001")["action"], "ready", "{adapter}: {case}");
            assert_eq!(h.turns(), ["001"], "{adapter}: {case}");
            assert_eq!(h.loop_end()["end"], "ready", "{adapter}: {case}");
            assert!(h.merge_calls().is_empty(), "{adapter}: {case}");
        }
    }
}

#[test]
fn restrictions_unmet_checks_and_other_goals_get_no_readiness_correction() {
    for adapter in ["claude", "codex"] {
        for (case, extra) in [
            ("merge", vec!["no_merge=true"]),
            ("merge", vec!["autodrive_dry_run=true"]),
            ("pending", vec![]),
            ("other-goal", vec![]),
        ] {
            let (h, _) = drive(adapter, case, &extra);
            assert_eq!(
                decision(&h, "001")["action"],
                "ready",
                "{adapter}: {extra:?} {case}"
            );
            assert_eq!(h.turns(), ["001"], "{adapter}: {case}");
            assert!(h.merge_calls().is_empty(), "{adapter}: {case}");
            assert_eq!(h.loop_end()["end"], "ready", "{adapter}: {case}");
        }
    }
}
