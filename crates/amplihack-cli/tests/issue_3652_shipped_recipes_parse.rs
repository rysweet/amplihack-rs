//! Issue #3652: the pinned runner accepts every recipe the bundle ships, and
//! every agent step the bundle ships gives its agent a task.
//!
//! From v0.8.1 the runner checks each step's `model:` and `effort:` values
//! and each `env` entry when it parses a recipe. The first test runs the
//! runner binary built at `claude-plugin/recipe-runner.rev` by
//! [`crate::pinned_runner`], as the other pinned-runner tests do, with
//! `--validate-only` on every `*.yaml` in `amplifier-bundle/recipes` and that
//! directory as `-R`. Each recipe must validate; a failure names the recipe
//! with the runner's exit status and output.
//!
//! `--validate-only` only warns when an agent step has no `prompt`, and the
//! runner then launches that agent with an empty task (it sends
//! `step.prompt`, or "" when there is none, and ignores `description`). The
//! second test therefore reads each recipe's steps and fails on any agent
//! step whose `prompt` is missing or blank, naming the recipe and the step.
//!
//! Both tests list the directory when they run, so a recipe added later is
//! checked as well.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repository root resolves")
}

/// Every `*.yaml` file directly in `recipe_dir`, sorted.
fn bundle_recipes(recipe_dir: &Path) -> Vec<PathBuf> {
    let mut recipes: Vec<PathBuf> = fs::read_dir(recipe_dir)
        .unwrap_or_else(|e| panic!("{} is not readable: {e}", recipe_dir.display()))
        .map(|entry| entry.expect("directory entry is readable").path())
        .filter(|path| path.is_file() && path.extension().is_some_and(|e| e == "yaml"))
        .collect();
    recipes.sort();
    // The bundle ships dozens of recipes. A count this low means the listing
    // read the wrong directory, and an empty pass would prove nothing.
    assert!(
        recipes.len() >= 60,
        "expected the bundle's recipes in {}, found {}",
        recipe_dir.display(),
        recipes.len()
    );
    recipes
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

#[test]
fn pinned_runner_validates_every_bundle_recipe() {
    let root = repo_root();
    let runner = crate::pinned_runner::pinned_runner(&root);
    let recipe_dir = root.join("amplifier-bundle/recipes");
    let recipes = bundle_recipes(&recipe_dir);

    let home = tempfile::tempdir().expect("a scratch HOME is created");
    let mut failed = Vec::new();
    for path in &recipes {
        let output = Command::new(&runner)
            .arg(path)
            .arg("--validate-only")
            .arg("--no-update-check")
            .arg("-R")
            .arg(&recipe_dir)
            .current_dir(&recipe_dir)
            .env("HOME", home.path())
            .env("RECIPE_RUNNER_NO_UPDATE_CHECK", "1")
            .stdin(Stdio::null())
            .output()
            .unwrap_or_else(|e| panic!("{} could not be started: {e}", runner.display()));
        if !output.status.success() {
            failed.push(format!(
                "{}: {} --validate-only exited with {}\nstdout: {}\nstderr: {}",
                file_name(path),
                runner.display(),
                output.status,
                String::from_utf8_lossy(&output.stdout).trim(),
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
    }
    assert!(
        failed.is_empty(),
        "{} of {} recipes in {} fail the pinned runner's --validate-only:\n{}",
        failed.len(),
        recipes.len(),
        recipe_dir.display(),
        failed.join("\n")
    );
}

/// The runner's rule for an agent step: `type: agent`, or no `type` with an
/// `agent` field and no `recipe` field, or no `type` with a `prompt` and no
/// `command` or `recipe`.
fn is_agent_step(step: &serde_yaml::Mapping) -> bool {
    let has = |key: &str| step.contains_key(key);
    match step.get("type").and_then(|t| t.as_str()) {
        Some(kind) => kind == "agent",
        None => !has("recipe") && (has("agent") || (has("prompt") && !has("command"))),
    }
}

#[test]
fn every_bundle_agent_step_has_a_prompt() {
    let recipe_dir = repo_root().join("amplifier-bundle/recipes");
    let recipes = bundle_recipes(&recipe_dir);

    let mut agent_steps = 0usize;
    let mut missing = Vec::new();
    for path in &recipes {
        let text = fs::read_to_string(path)
            .unwrap_or_else(|e| panic!("{} is not readable: {e}", path.display()));
        let doc: serde_yaml::Value = serde_yaml::from_str(&text)
            .unwrap_or_else(|e| panic!("{} is not YAML: {e}", file_name(path)));
        let Some(steps) = doc.get("steps").and_then(|s| s.as_sequence()) else {
            continue;
        };
        for (index, step) in steps.iter().enumerate() {
            let Some(step) = step.as_mapping() else {
                continue;
            };
            if !is_agent_step(step) {
                continue;
            }
            agent_steps += 1;
            let has_task = step
                .get("prompt")
                .and_then(|p| p.as_str())
                .is_some_and(|p| !p.trim().is_empty());
            if !has_task {
                let id = step
                    .get("id")
                    .and_then(|i| i.as_str())
                    .map_or_else(|| format!("<index {index}>"), str::to_owned);
                missing.push(format!("{}: step '{id}'", file_name(path)));
            }
        }
    }
    // The bundle's workflows are mostly agent steps; none found means the
    // step reading is broken, not that every step is fine.
    assert!(
        agent_steps > 0,
        "found no agent steps in {}",
        recipe_dir.display()
    );
    assert!(
        missing.is_empty(),
        "{} of {agent_steps} agent steps in {} have no prompt, so the runner \
         would start their agents with an empty task:\n{}",
        missing.len(),
        recipe_dir.display(),
        missing.join("\n")
    );
}
