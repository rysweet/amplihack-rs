//! Issue #1621: the run summary's `Agent harnesses:` section, built from the
//! step records. Checked by the labels and harness values the section pairs,
//! not by its sentences.

use super::super::*;
use crate::commands::profile::harness_overflow::record::Record;
use crate::commands::profile::harness_overflow::{Harness, Reason};
use crate::commands::recipe::run::format::agent_harness_lines;

fn record(seq: u64, harness: Harness, from: Option<(Harness, Reason)>) -> Record {
    let mut r = Record::new(harness, from);
    r.seq = seq;
    r
}

fn step(id: &str, status: &str) -> RecipeRunStepResult {
    RecipeRunStepResult {
        step_id: id.to_string(),
        status: status.to_string(),
        ..Default::default()
    }
}

/// The `label: value` pairs of the section's entry lines.
fn pairs(lines: &[String]) -> Vec<(String, String)> {
    lines
        .iter()
        .skip(1)
        .filter_map(|l| l.strip_prefix("  "))
        .filter_map(|l| l.split_once(": "))
        .filter(|(label, _)| !label.contains(' ') || label.starts_with("record "))
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect()
}

#[test]
fn no_records_no_section() {
    assert!(agent_harness_lines(&[], &[step("s1", "completed")]).is_empty());
}

#[test]
fn records_pair_with_the_steps_that_ran() {
    let records = [
        record(1, Harness::Claude, None),
        record(
            2,
            Harness::Codex,
            Some((Harness::Claude, Reason::SpendLimit)),
        ),
    ];
    let steps = [
        step("plan", "completed"),
        step("skipped-one", "skipped"),
        step("build", "completed"),
    ];
    let lines = agent_harness_lines(&records, &steps);
    assert_eq!(lines[0], "Agent harnesses:");
    let got = pairs(&lines);
    assert_eq!(got[0], ("plan".to_string(), "claude".to_string()));
    assert_eq!(got[1].0, "build");
    assert!(got[1].1.starts_with("codex "));
    assert!(got[1].1.contains("claude"));
    assert!(got[1].1.contains("spend_limit"));
}

#[test]
fn records_that_do_not_line_up_are_labelled_by_number() {
    let records = [record(1, Harness::Codex, None)];
    let steps = [step("a", "completed"), step("b", "completed")];
    let lines = agent_harness_lines(&records, &steps);
    let got = pairs(&lines);
    assert_eq!(got, [("record 1".to_string(), "codex".to_string())]);
    assert!(
        !lines
            .iter()
            .any(|l| l.contains("  a:") || l.contains("  b:"))
    );
}
