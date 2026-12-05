//! Issue #3652: every shipped recipe loads under the pinned runner.
//!
//! From v0.8.1 the runner checks each step's `model:` and `effort:` values
//! and each `env` entry. A value written out in full is checked when the
//! recipe is parsed; a value holding a `{{...}}` placeholder is checked only
//! after it is rendered, at the step. This file covers both halves for the
//! recipes amplihack ships:
//!
//! - every shipped recipe is parsed by `RecipeParser` from the
//!   `recipe-runner-rs` revision in `crates/amplihack-cli/Cargo.toml`, the
//!   same code `recipe-runner-rs --validate-only` runs, and must load;
//! - no non-bash step in a shipped recipe writes `model:` or `effort:` with a
//!   placeholder, so the parse-time check above has already seen every value
//!   the run-time check will see;
//! - the runner binary itself, built at `claude-plugin/recipe-runner.rev` by
//!   [`crate::pinned_runner`], accepts every `*.yaml` in
//!   `amplifier-bundle/recipes` under `--validate-only`, with that directory
//!   as `-R`. The directory is listed when the test runs, so a recipe added
//!   later is checked as well.
//!
//! The shipped recipes are the `*.yaml` files in `amplifier-bundle/recipes`
//! and in each `amplifier-bundle/skills/*/recipe` directory. A recipe that
//! fails is named in the assertion message with the runner's reason.
//!
//! Two shipped recipes do not load under any runner revision amplihack has
//! pinned, v0.7.0 (`2833a0b8`) included: each uses a step type (`skill`,
//! `loop`) that the runner's `StepType` has never had. They are listed in
//! [`KNOWN_FAILURES`] with the issue that tracks each. The test requires the
//! set of failing recipes to equal that list exactly, so a new failure fails
//! the test, and so does a listed recipe that starts to load.

use recipe_runner_rs::models::StepType;
use recipe_runner_rs::parser::RecipeParser;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Shipped recipes that fail to parse at both the v0.7.0 and the v0.8.1 pin,
/// each with the step type the runner rejects and the issue that tracks it.
const KNOWN_FAILURES: &[(&str, &str, &str)] = &[
    (
        "amplifier-bundle/recipes/code-atlas.yaml",
        "unknown variant `skill`",
        "#3657",
    ),
    (
        "amplifier-bundle/skills/silent-degradation-audit/recipe/audit-workflow.yaml",
        "unknown variant `loop`",
        "#3658",
    ),
];

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repository root resolves")
}

fn yaml_files_in(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries {
        let path = entry.expect("directory entry is readable").path();
        if path.is_file() && path.extension().is_some_and(|e| e == "yaml" || e == "yml") {
            out.push(path);
        }
    }
}

fn bundle_recipe_dir() -> PathBuf {
    repo_root().join("amplifier-bundle/recipes")
}

fn shipped_recipes() -> Vec<PathBuf> {
    let root = repo_root();
    let bundle = root.join("amplifier-bundle");
    let mut recipes = Vec::new();
    yaml_files_in(&bundle.join("recipes"), &mut recipes);
    let skills = fs::read_dir(bundle.join("skills")).expect("amplifier-bundle/skills is readable");
    for skill in skills {
        let skill = skill.expect("skill entry is readable").path();
        yaml_files_in(&skill.join("recipe"), &mut recipes);
    }
    recipes.sort();
    recipes
}

fn display(path: &Path) -> String {
    path.strip_prefix(repo_root())
        .unwrap_or(path)
        .display()
        .to_string()
}

#[test]
fn every_shipped_recipe_parses_under_the_pinned_runner() {
    let recipes = shipped_recipes();
    // The bundle ships dozens of recipes. A count this low means the search
    // found the wrong directory, and an empty pass would prove nothing.
    assert!(
        recipes.len() >= 60,
        "expected the shipped recipes, found {}: {:?}",
        recipes.len(),
        recipes.iter().map(|p| display(p)).collect::<Vec<_>>()
    );

    let parser = RecipeParser::new().without_field_warnings();
    let mut unexpected = Vec::new();
    let mut known_seen = Vec::new();
    for path in &recipes {
        let shown = display(path);
        let known = KNOWN_FAILURES.iter().find(|(p, _, _)| *p == shown);
        match (parser.parse_file(path), known) {
            (Ok(_), None) => {}
            (Ok(_), Some((_, _, issue))) => unexpected.push(format!(
                "{shown}: now loads; remove it from KNOWN_FAILURES and close {issue}"
            )),
            (Err(error), Some((_, reason, issue))) => {
                let error = error.to_string();
                if error.contains(reason) {
                    known_seen.push(shown);
                } else {
                    unexpected.push(format!(
                        "{shown}: fails for a reason other than the one tracked in {issue}: {error}"
                    ));
                }
            }
            (Err(error), None) => unexpected.push(format!("{shown}: {error}")),
        }
    }
    for (path, _, issue) in KNOWN_FAILURES {
        if !recipes.iter().any(|r| display(r) == *path) {
            unexpected.push(format!(
                "{path}: listed in KNOWN_FAILURES ({issue}) but no longer shipped"
            ));
        }
    }
    assert!(
        unexpected.is_empty(),
        "{} of {} shipped recipes do not match the expected parse result under the pinned \
         runner:\n{}",
        unexpected.len(),
        recipes.len(),
        unexpected.join("\n")
    );
    assert_eq!(known_seen.len(), KNOWN_FAILURES.len());
}

#[test]
fn no_shipped_agent_step_defers_its_launch_values_to_run_time() {
    let parser = RecipeParser::new().without_field_warnings();
    let mut deferred = Vec::new();
    for path in shipped_recipes() {
        // A recipe that does not parse is reported by the test above.
        let Ok(recipe) = parser.parse_file(&path) else {
            continue;
        };
        for step in &recipe.steps {
            // The runner never resolves a bash step's launch fields.
            if step.effective_type() == StepType::Bash {
                continue;
            }
            for (field, value) in [("model", &step.model), ("effort", &step.effort)] {
                if value.as_deref().is_some_and(|v| v.contains("{{")) {
                    deferred.push(format!("{} step '{}': {field}", display(&path), step.id));
                }
            }
        }
    }
    assert!(
        deferred.is_empty(),
        "these launch values are checked only after rendering, so parsing the recipe does not \
         show that they load; give each a test that renders it under the pinned runner, or \
         write the value out in full:\n{}",
        deferred.join("\n")
    );
}

#[test]
fn pinned_runner_validates_every_bundle_recipe() {
    let runner = crate::pinned_runner::pinned_runner(&repo_root());
    let recipe_dir = bundle_recipe_dir();
    let mut recipes = Vec::new();
    yaml_files_in(&recipe_dir, &mut recipes);
    recipes.sort();
    assert!(
        recipes.len() >= 60,
        "expected the bundle's recipes in {}, found {}",
        recipe_dir.display(),
        recipes.len()
    );

    let home = tempfile::tempdir().expect("a scratch HOME is created");
    let mut unexpected = Vec::new();
    for path in &recipes {
        let shown = display(path);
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
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let known = KNOWN_FAILURES.iter().find(|(p, _, _)| *p == shown);
        match (output.status.success(), known) {
            (true, None) => {}
            (true, Some((_, _, issue))) => unexpected.push(format!(
                "{shown}: now validates; remove it from KNOWN_FAILURES and close {issue}"
            )),
            (false, Some((_, reason, _))) if stderr.contains(reason) || stdout.contains(reason) => {
            }
            (false, _) => unexpected.push(format!(
                "{shown}: {} --validate-only exited with {}\nstdout: {}\nstderr: {}",
                runner.display(),
                output.status,
                stdout.trim(),
                stderr.trim()
            )),
        }
    }
    assert!(
        unexpected.is_empty(),
        "{} of {} recipes in {} do not get the expected result from the pinned runner's \
         --validate-only:\n{}",
        unexpected.len(),
        recipes.len(),
        display(&recipe_dir),
        unexpected.join("\n")
    );
}
