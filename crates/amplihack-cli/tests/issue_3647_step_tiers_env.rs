//! Issue #3647: `AMPLIHACK_STEP_TIERS` is a step-to-tier table for one run.
//!
//! Runs the real `amplihack recipe run` against a stand-in recipe runner that
//! copies the recipe it is given into a record file and reports one
//! successful step. Each test compares the recorded recipe with a baseline
//! run, so only behaviour is asserted: which `model:` each step has in the
//! recipe the runner received. No message text is checked here.

#![cfg(unix)]

use crate::support::amplihack_bin::amplihack_bin;
use std::fs;
use std::path::PathBuf;
use std::process::Stdio;

/// `amplihack recipe run` probes the runner with `--capabilities` first.
const CAPABILITIES: &str = r#"case "$*" in --capabilities) printf '%b\n' '\173"schema_version":1,"version":"fixture","capabilities":["codex_exec","durable_recovery_v1"]\175'; exit 0 ;; esac
"#;

/// Copy the positional recipe, the first argument, into the record file.
const STUB_RUNNER: &str = r#"cat "$1" > "$RECORDED_RECIPE"
cat <<'JSON'
{"recipe_name":"sample-run-tiers","success":true,"step_results":[{"step_id":"decide","status":"success","output":"done"}],"context":{}}
JSON
exit 0
"#;

const RECIPE: &str = r#"name: sample-run-tiers
description: Two agent steps and one bash step
version: 1.0.0
context: {}
steps:
  - id: decide
    agent: "amplihack:architect"
    model: "fast"
    prompt: |
      Decide it.
  - id: step-08-implement
    agent: "amplihack:builder"
    model: "fast"
    prompt: |
      Build it.
  - id: run-the-build
    type: bash
    command: "true"
"#;

/// Run the fixture with `tier_file` as the instance's tier file and
/// `step_tiers` as `AMPLIHACK_STEP_TIERS` (`None` leaves it unset), and
/// return the recipe text the runner was given.
fn recorded_recipe(tier_file: &str, step_tiers: Option<&str>) -> String {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let (home, tools) = (root.join("home"), root.join("tools"));
    let amplihack_home = home.join(".amplihack");
    for dir in [&home, &tools, &amplihack_home] {
        fs::create_dir_all(dir).unwrap();
    }
    fs::write(amplihack_home.join("model-tiers.toml"), tier_file).unwrap();

    let runner: PathBuf = tools.join("recipe-runner-rs");
    crate::support::exec_stub::write_executable(
        &runner,
        format!("#!/bin/sh\n{CAPABILITIES}{STUB_RUNNER}"),
        0o755,
    );
    let recipe = root.join("recipe.yaml");
    fs::write(&recipe, RECIPE).unwrap();
    let log_path = root.join("round.log");
    let log = fs::File::create(&log_path).unwrap();
    let record = root.join("recorded.yaml");

    let mut cmd = crate::isolated_amplihack::isolated(amplihack_bin());
    cmd.args(["recipe", "run"])
        .arg(&recipe)
        .arg("-w")
        .arg(root)
        .current_dir(root)
        .env(
            "PATH",
            format!("{}:/usr/local/bin:/usr/bin:/bin", tools.display()),
        )
        .env("HOME", &home)
        .env("RECIPE_RUNNER_RS_PATH", &runner)
        .env("RECORDED_RECIPE", &record)
        .env("AMPLIHACK_AGENT_BINARY", "claude")
        .env("AMPLIHACK_HOME", &amplihack_home)
        .env("AMPLIHACK_NONINTERACTIVE", "1")
        .env("AMPLIHACK_NO_FRESHNESS_CHECK", "1")
        .env("AMPLIHACK_SKIP_AUTO_INSTALL", "1")
        .env("AMPLIHACK_SKIP_POWER_STEERING", "1")
        .env("AMPLIHACK_SKIP_REFLECTION", "1")
        .env_remove("AMPLIHACK_STEP_TIERS")
        .env_remove("AMPLIHACK_FORCE_MODEL")
        .stdin(Stdio::null())
        .stdout(log.try_clone().unwrap())
        .stderr(log);
    if let Some(value) = step_tiers {
        cmd.env("AMPLIHACK_STEP_TIERS", value);
    }
    let status = cmd.status().expect("failed to run amplihack");
    let text = fs::read_to_string(&log_path).unwrap();
    assert!(
        status.success(),
        "a tier preference never stops a run; exit {:?}:\n{text}",
        status.code()
    );
    fs::read_to_string(&record)
        .unwrap_or_else(|e| panic!("the runner recorded no recipe ({e}):\n{text}"))
}

/// The `model:` of every step in `text`, by step id, in recipe order.
fn models(text: &str) -> Vec<(String, Option<String>)> {
    let recipe: serde_yaml::Value = serde_yaml::from_str(text).expect("recorded YAML parses");
    recipe
        .get("steps")
        .and_then(serde_yaml::Value::as_sequence)
        .expect("the recipe has steps")
        .iter()
        .map(|step| {
            let id = step.get("id").and_then(serde_yaml::Value::as_str);
            let model = step.get("model").and_then(serde_yaml::Value::as_str);
            (id.unwrap().to_string(), model.map(str::to_string))
        })
        .collect()
}

fn expected(decide: &str, implement: &str) -> Vec<(String, Option<String>)> {
    vec![
        ("decide".to_string(), Some(decide.to_string())),
        ("step-08-implement".to_string(), Some(implement.to_string())),
        ("run-the-build".to_string(), None),
    ]
}

const NO_STEP_TIERS: &str = "version = 1\n";

#[test]
fn the_variable_sets_one_steps_tier_and_no_other_step_changes() {
    let recorded = recorded_recipe(NO_STEP_TIERS, Some("decide=standard"));
    assert_eq!(models(&recorded), expected("standard", "fast"));
}

#[test]
fn unset_or_empty_the_runner_gets_the_same_recipes_as_without_it() {
    let file = "version = 1\n\n[step_tiers]\ndecide = \"strong\"\n";
    let baseline = recorded_recipe(file, None);
    assert_eq!(models(&baseline), expected("strong", "fast"));
    assert_eq!(recorded_recipe(file, Some("")), baseline);
    assert_eq!(recorded_recipe(file, Some("   ")), baseline);
    assert_eq!(
        recorded_recipe(NO_STEP_TIERS, None),
        RECIPE,
        "with nothing configured the recipe reaches the runner as written"
    );
}

#[test]
fn the_variable_wins_for_its_step_and_the_files_other_entries_apply() {
    let file = "version = 1\n\n[step_tiers]\ndecide = \"strong\"\nstep-08-implement = \"strong\"\n";
    let recorded = recorded_recipe(file, Some("decide=standard"));
    assert_eq!(models(&recorded), expected("standard", "strong"));
}

#[test]
fn an_unknown_step_or_tier_word_changes_nothing() {
    let file = "version = 1\n\n[step_tiers]\ndecide = \"strong\"\n";
    let baseline = recorded_recipe(file, None);
    for value in [
        "nosuchstep=standard",
        "decide=bogus",
        "decide",
        "run-the-build=strong",
    ] {
        assert_eq!(recorded_recipe(file, Some(value)), baseline, "{value}");
    }
    assert_eq!(
        recorded_recipe(NO_STEP_TIERS, Some("nosuchstep=standard,decide=bogus")),
        RECIPE
    );
}
