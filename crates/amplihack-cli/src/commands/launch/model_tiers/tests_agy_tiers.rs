//! Issue #3827 (TDD): model tiers on agy, Google's Antigravity CLI.
//!
//! agy 1.6.1 takes `--model <id>` and `--effort <level>` (`agy --help`,
//! frozen in `../fixtures/agy-help-1.6.1.txt`). Its documented effort words
//! are `low`, `medium`, `high`, `xhigh` and `max`. Which models an account
//! has depends on its plan, and its default may be Orchestrator, whose effort
//! is not adjustable. So the shipped `agy` column names no model and no
//! effort, and every tier runs agy's own default. An instance's cell reaches
//! agy as `--model` and `--effort`, and the record names `agy:<tier>`.
//!
//! Pure: no tier file, home directory or environment is read.

use super::resolve::{Request, Resolution, resolve};
use super::table::{Effort, Table, Tier};
use super::{EffortOutcome, claude_effort_added, reasoning_effort};
use crate::commands::launch::agy_args::AGY_HELP_FIXTURE;

fn argv(words: &[&str]) -> Vec<String> {
    words.iter().map(|w| (*w).to_string()).collect()
}

fn request<'a>(args: &'a [String], table: &'a Table) -> Request<'a> {
    Request {
        harness: "agy",
        argv: args,
        table,
        force: None,
        default_model: None,
        through_gateway: false,
        local_model: false,
    }
}

fn model_of(resolution: &Resolution) -> Option<&str> {
    let mut found = None;
    let mut i = 0;
    while i < resolution.argv.len() {
        if resolution.argv[i] == "--model" {
            found = resolution.argv.get(i + 1).map(String::as_str);
            i += 2;
        } else {
            i += 1;
        }
    }
    found
}

fn instance(text: &str) -> Table {
    let (table, notices) = Table::parse_override(text).expect("the override parses");
    assert!(notices.is_empty(), "{notices:?}");
    table.merged_over(Table::shipped())
}

#[test]
fn the_shipped_table_has_an_agy_column_with_no_cells() {
    let table = Table::shipped();
    assert!(table.has_column("agy"));
    for tier in Tier::ALL {
        assert_eq!(table.entry("agy", tier), None, "agy/{}", tier.as_str());
    }
}

#[test]
fn a_shipped_agy_tier_runs_agys_own_default_and_is_recorded_as_agy() {
    let table = Table::shipped();
    for tier in Tier::ALL {
        let args = argv(&["--model", tier.as_str(), "-p", "go"]);
        let out = resolve(&request(&args, table));
        assert_eq!(out.argv, argv(&["-p", "go"]), "agy/{}", tier.as_str());
        assert_eq!(out.effort, None);
        let record = out.record.expect("a tiered agy launch is recorded");
        assert_eq!(record.harness, "agy");
        assert_eq!(record.column, "agy");
        assert_eq!(record.tier, Some(tier));
        assert_eq!(record.effective_model, None);
        assert!(record.fallback.is_some(), "{record:?}");
    }
}

#[test]
fn an_instance_agy_cell_reaches_agy_as_model_and_effort() {
    let table =
        instance("version = 1\n[agy.strong]\nmodel = \"gemini-helium\"\neffort = \"xhigh\"\n");
    let args = argv(&["--model", "strong", "-p", "go"]);
    let out = resolve(&request(&args, &table));
    assert_eq!(model_of(&out), Some("gemini-helium"));
    assert_eq!(out.effort, Effort::parse("xhigh"));
    let record = out.record.expect("recorded");
    assert_eq!(record.column, "agy");
    assert_eq!(record.effective_effort, Effort::parse("xhigh"));

    let (argv_out, outcome) = reasoning_effort("agy", out.argv, out.effort);
    assert_eq!(outcome, EffortOutcome::Added(Effort::Xhigh));
    assert_eq!(&argv_out[..2], argv(&["--effort", "xhigh"]).as_slice());
}

#[test]
fn agys_effort_flag_is_in_its_help() {
    assert!(
        AGY_HELP_FIXTURE
            .lines()
            .any(|line| line.trim_start().starts_with("--effort ")),
        "agy --help lists --effort"
    );
}

#[test]
fn agy_accepts_its_documented_effort_words_and_not_minimal() {
    for word in ["low", "medium", "high", "xhigh", "max"] {
        let text = format!("version = 1\n[agy.fast]\neffort = \"{word}\"\n");
        let (table, notices) = Table::parse_override(&text).expect("parses");
        assert!(notices.is_empty(), "{word}: {notices:?}");
        assert_eq!(
            table.entry("agy", Tier::Fast).and_then(|e| e.effort),
            Effort::parse(word)
        );
    }
    let (table, notices) =
        Table::parse_override("version = 1\n[agy.fast]\neffort = \"minimal\"\n").expect("parses");
    assert!(!notices.is_empty(), "minimal is not an agy effort");
    assert_eq!(table.entry("agy", Tier::Fast).and_then(|e| e.effort), None);
}

#[test]
fn a_callers_own_agy_effort_is_kept() {
    let args = argv(&["--effort", "low", "-p", "go"]);
    let (out, outcome) = reasoning_effort("agy", args.clone(), Effort::parse("high"));
    assert_eq!(outcome, EffortOutcome::CallerChose);
    assert_eq!(out, args);
}

/// agy reports version 1.6.1, older than the Claude Code version that
/// first took `--effort`. The Claude version gate must not take agy's
/// effort back off.
#[test]
fn an_agy_effort_is_never_withdrawn_by_the_claude_version_gate() {
    let outcome = EffortOutcome::Added(Effort::High);
    assert!(!claude_effort_added("agy", &outcome));
    assert!(!claude_effort_added("codex", &outcome));
    assert!(claude_effort_added("claude", &outcome));
    assert!(!claude_effort_added(
        "claude",
        &EffortOutcome::NotApplicable
    ));
}
