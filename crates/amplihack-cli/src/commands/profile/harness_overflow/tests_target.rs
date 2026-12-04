//! Issue #1621: which listed harness a step runs on, and which harness
//! choices count as explicit.

use super::form::Form;
use super::{Harness, Held, Step, Target, explicit_choice};
use amplihack_utils::agent_binary::{InheritedBinary, SessionMarker};
use std::collections::BTreeSet;
use std::path::PathBuf;

fn step(list: &[&str], held: Option<Held>) -> Step {
    Step {
        list: list.iter().map(|s| s.to_string()).collect(),
        run_dir: PathBuf::from("/run"),
        primary: Harness::Claude,
        held,
        form: Some(Form {
            system_prompt_file: PathBuf::from("/run/p.md"),
            tier: None,
        }),
        reported: BTreeSet::new(),
    }
}

/// Holds the env lock with the run's recipe log unset, so a reported skip
/// reaches only stderr.
pub(super) fn quiet() -> (
    std::sync::MutexGuard<'static, ()>,
    crate::test_support::EnvGuard,
) {
    let lock = crate::test_support::env_lock()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    (
        lock,
        crate::test_support::EnvGuard::unset(["AMPLIHACK_RECIPE_LOG"]),
    )
}

const CODEX: Option<Target> = Some(Target {
    harness: Harness::Codex,
});

#[test]
fn the_first_ready_harness_with_an_adapter_is_chosen() {
    let (_lock, _log) = quiet();
    let mut s = step(&["claude", "copilot", "codex"], None);
    assert_eq!(s.target_with(&|_| true, &|_| true), CODEX);
}

#[test]
fn a_harness_not_installed_or_not_logged_in_is_passed_over() {
    let (_lock, _log) = quiet();
    let mut s = step(&["codex"], None);
    assert_eq!(s.target_with(&|_| false, &|_| true), None);
    assert_eq!(s.target_with(&|_| true, &|_| false), None);
    assert_eq!(s.target_with(&|_| true, &|_| true), CODEX);
}

#[test]
fn each_pass_over_is_reported_once_per_step() {
    let (_lock, _log) = quiet();
    let mut s = step(&["copilot", "codex"], None);
    s.target_with(&|_| true, &|_| false);
    s.target_with(&|_| true, &|_| false);
    let reported: Vec<&str> = s.reported.iter().map(String::as_str).collect();
    assert_eq!(reported, ["codex:not_logged_in", "copilot:no_adapter"]);
}

#[test]
fn a_held_step_has_no_target_and_asks_nothing() {
    let (_lock, _log) = quiet();
    for held in [Held::ExplicitChoice, Held::LaunchForm] {
        let mut s = step(&["codex"], Some(held));
        assert!(!s.may_overflow());
        assert!(s.form().is_none());
        let ask = |_: Harness| -> bool { panic!("a held step reads nothing") };
        assert_eq!(s.target_with(&ask, &ask), None);
    }
}

#[test]
fn explicit_choices_are_the_untagged_value_the_users_config_and_a_configured_key() {
    assert!(explicit_choice(
        InheritedBinary::Explicit("claude".into()),
        false
    ));
    assert!(explicit_choice(
        InheritedBinary::UserConfig("claude".into()),
        false
    ));
    assert!(explicit_choice(InheritedBinary::Absent, true));
    assert!(!explicit_choice(InheritedBinary::Absent, false));
    assert!(!explicit_choice(InheritedBinary::DefaultGuess, false));
    assert!(!explicit_choice(
        InheritedBinary::Inherited("claude".into()),
        false
    ));
    assert!(!explicit_choice(
        InheritedBinary::SessionDescribed(SessionMarker {
            variable: amplihack_utils::agent_binary::SOURCE_ENV,
            binary: "claude",
        }),
        false
    ));
}
