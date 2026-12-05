//! Issue #3652: the pinned runner accepts every recipe the bundle ships.
//!
//! From v0.8.1 the runner checks each step's `model:` and `effort:` values
//! and each `env` entry when it parses a recipe. This test runs the runner
//! binary built at `claude-plugin/recipe-runner.rev` by
//! [`crate::pinned_runner`], as the other pinned-runner tests do, with
//! `--validate-only` on every `*.yaml` in `amplifier-bundle/recipes` and that
//! directory as `-R`. The directory is listed when the test runs, so a recipe
//! added later is checked as well. Each recipe must validate; a failure names
//! the recipe with the runner's exit status and output.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repository root resolves")
}

#[test]
fn pinned_runner_validates_every_bundle_recipe() {
    let root = repo_root();
    let runner = crate::pinned_runner::pinned_runner(&root);
    let recipe_dir = root.join("amplifier-bundle/recipes");
    let mut recipes: Vec<PathBuf> = fs::read_dir(&recipe_dir)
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
                path.file_name().unwrap_or_default().to_string_lossy(),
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
