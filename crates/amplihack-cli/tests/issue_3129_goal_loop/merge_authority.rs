//! Merge permission and readiness feedback through the real goal recipes and
//! pinned runner. Both CLI adapters use controlled agents and stand-in GitHub
//! responses. These tests exercise dispatch and continuation, not model judgment
//! or a live merge. The adapter consumes the authority JSON supplied to the
//! turn, rather than deciding permission from its nested invocation.

#![cfg(target_os = "linux")]

use super::support::{Harness, PR_BRANCH, describe, git};
use crate::support::exec_stub::write_executable;
use serde_json::{Value, json};
use std::fs;
use std::process::Output;

const FEEDBACK: &str =
    "This drive permits merging and the conditions are met. Reconsider readiness in the next turn.";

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
  local turn="" d authority action
  for d in "$STUB_STATE_DIR"/turns/*; do
    [ ! -f "$d/reading.json" ] || turn="$d"
  done
  if [ -z "$turn" ]; then echo '{}'; return; fi
  if [ -f "$turn/decision.json" ]; then
    cp "$turn/decision.json" "$turn/before-assessment.json"
    echo assessed >> "$STUB_LOG/assessments"
    [ "$CASE" != assessment-fails ] || return 1
    if jq -e '
      .goal as $g |
      $g.merge_authority.effective == true and
      $g.checks.state == "passed" and $g.checks.error == null and
      $g.pr.merge_state == "CLEAN" and $g.repo.clean == true and
      any($g.reviews.crusty[]?; .reviewed_head == $g.pr.head and .concerns == 0) and
      all(.outcomes[]?; .status == "met" or .status == "rejected")
    ' "$turn/reading.json" >/dev/null 2>&1; then
      jq --arg why "$FEEDBACK" '.action="continue" | .why=$why' \
        "$turn/decision.json" > "$turn/feedback.json"
      mv "$turn/feedback.json" "$turn/decision.json"
    fi
    echo '{}'
    return
  fi
  # A JSON value supplied by the production authority-reading step. The rest
  # of the rendered prompt is opaque to this controlled adapter.
  authority=$(printf '%s\n' "$prompt" | jq -Rr 'fromjson? | objects | select(has("effective")) | .effective')
  printf '%s\n' "$authority" > "$turn/supplied-authority"
  action=ready
  if [ "$authority" = true ] && { [ "$CASE" = merge ] || [ "${turn##*/}" != 001 ]; }; then action=merge; fi
  jq -n --arg action "$action" --arg head "$(jq -r '.goal.pr.head' "$turn/reading.json")" \
    '{action:$action,args:{head:$head,text:"The pull request is ready."},outcomes:[],why:"Controlled turn decision."}'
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
    let mut args = vec!["no_merge=false"];
    args.extend_from_slice(extra);
    let mut command = h.drive_command("auto-drive-to-merge", &args);
    command
        .env("AMPLIHACK_AGENT_BINARY", adapter)
        .env("CASE", case)
        .env("FEEDBACK", FEEDBACK)
        .env("CODEX_HOME", h.home.join(".codex"))
        .env("AMPLIHACK_CODEX_BINARY_PATH", h.bin.join("codex"));
    let out = command.output().unwrap();
    let report = Harness::outcome(&out);
    let expects_merge = (case == "merge" && extra.is_empty()) || case == "ready-first";
    let merging_off = extra.contains(&"no_merge=true") || extra.contains(&"autodrive_dry_run=true");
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
        for name in [
            "adapter-calls",
            "assessments",
            "state/turns/001/reading.json",
            "state/turns/001/decision.json",
            "state/turns/001/before-assessment.json",
            "state/turns/001/turn.log",
        ] {
            if let Ok(text) = fs::read_to_string(h.base.join(name)) {
                details.push_str(&format!("\n{name}: {text}"));
            }
        }
        details
    };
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

fn decision(h: &Harness, turn: &str) -> Value {
    serde_json::from_slice(
        &fs::read(h.state.join("turns").join(turn).join("decision.json")).unwrap(),
    )
    .unwrap()
}

#[test]
fn authorized_ready_turn_selects_merge_through_both_adapters() {
    for adapter in ["claude", "codex"] {
        let (h, _) = drive(adapter, "merge", &[]);
        assert_eq!(decision(&h, "001")["action"], "merge", "{adapter}");
        assert_eq!(h.turns(), ["001"], "{adapter}");
        assert_eq!(h.merge_calls().len(), 1, "{adapter}");
        assert_eq!(h.loop_end()["end"], "merged", "{adapter}");
        assert!(!h.base.join("assessments").exists(), "{adapter}");
    }
}

#[test]
fn premature_ready_gets_a_reason_and_another_turn_through_both_adapters() {
    for adapter in ["claude", "codex"] {
        let (h, _) = drive(adapter, "ready-first", &[]);
        let d = decision(&h, "001");
        assert_eq!(d["action"], "continue", "{adapter}: {d}");
        assert_eq!(d["why"], FEEDBACK, "{adapter}");
        let before: Value = serde_json::from_slice(
            &fs::read(h.state.join("turns/001/before-assessment.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(before["action"], "ready", "{adapter}");
        let mut expected = before;
        expected["action"] = json!("continue");
        expected["why"] = json!(FEEDBACK);
        assert_eq!(d, expected, "only action and reason change: {adapter}");
        assert_eq!(h.result("001")["outcome"], "continued", "{adapter}");
        assert!(h.record("001").contains(FEEDBACK), "{adapter}");
        assert_eq!(h.reading("002")["previous"]["action"], "continue");
        assert_eq!(decision(&h, "002")["action"], "merge", "{adapter}");
        assert_eq!(h.turns(), ["001", "002"], "{adapter}");
        assert_eq!(h.merge_calls().len(), 1, "{adapter}");
    }
}

#[test]
fn inconclusive_readings_and_failed_assessments_preserve_ready() {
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
