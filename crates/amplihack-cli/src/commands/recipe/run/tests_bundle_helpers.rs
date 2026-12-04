//! Execute the workflow's helper calls against stand-in bundles.

#![cfg(unix)]

use serde_json::{Value, json};
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const HELPER: &str = "amplifier-bundle/tools/autodrive_build_run.sh";
const STEPS: [&str; 3] = ["build-goal-setup", "build-loop", "build-report"];

struct Fixture {
    _temp: tempfile::TempDir,
    home: PathBuf,
    first: PathBuf,
    second: PathBuf,
    published: PathBuf,
    record: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().canonicalize().unwrap();
        let home = base.join("home");
        let first = home.join(".amplihack/releases/first");
        let second = home.join(".amplihack/releases/second");
        for root in [&first, &second] {
            fs::create_dir_all(root.join("amplifier-bundle/tools")).unwrap();
            fs::write(
                root.join(HELPER),
                r#"set -eu
printf '{"helper":"%s","action":"%s","runtime":"%s"}\n' "$0" "$1" "${AMPLIHACK_HOME:-}" > "$AMPLIHACK_HELPER_RECORD"
"#,
            )
            .unwrap();
        }
        let published = home.join(".amplihack/amplifier-bundle");
        symlink(first.join("amplifier-bundle"), &published).unwrap();
        Self {
            _temp: temp,
            home,
            first,
            second,
            published,
            record: base.join("record.json"),
        }
    }

    fn publish_second(&self) {
        fs::remove_file(&self.published).unwrap();
        symlink(self.second.join("amplifier-bundle"), &self.published).unwrap();
    }

    fn run(&self, step: &str, selected: &Path, runtime: Option<&Path>) -> Output {
        self.run_recipe("default-workflow", step, selected, runtime)
    }

    fn run_recipe(
        &self,
        name: &str,
        step: &str,
        selected: &Path,
        runtime: Option<&Path>,
    ) -> Output {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("../../amplifier-bundle/recipes/{name}.yaml"));
        let recipe: serde_yaml::Value =
            serde_yaml::from_str(&fs::read_to_string(path).unwrap()).unwrap();
        let command = recipe["steps"]
            .as_sequence()
            .unwrap()
            .iter()
            .find(|entry| entry["id"].as_str() == Some(step))
            .unwrap()["command"]
            .as_str()
            .unwrap();
        let mut process = Command::new("bash");
        process
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("HOME", &self.home)
            .env("REPO_PATH", &self.home)
            .env("TASK_DESCRIPTION", "sample task")
            .env("AMPLIHACK_WORKTREE_LOCK_FILE", self.home.join("lock"))
            .env("AMPLIHACK_BUNDLE_ROOT", selected)
            .env("AMPLIHACK_HELPER_RECORD", &self.record)
            .env("RECIPE_VAR_build_goal_setup", "{\"state_dir\":\"state\"}")
            .current_dir(&self.home)
            .arg("-c")
            .arg(command);
        if let Some(runtime) = runtime {
            process.env("AMPLIHACK_HOME", runtime);
        }
        process.output().unwrap()
    }

    fn assert_calls(&self, root: &Path, runtime: Option<&Path>) {
        for (step, action) in STEPS.into_iter().zip(["setup", "loop", "report"]) {
            let output = self.run(step, root, runtime);
            assert!(output.status.success(), "{step}: {output:?}");
            let record: Value = serde_json::from_slice(&fs::read(&self.record).unwrap()).unwrap();
            assert_eq!(record["helper"], json!(root.join(HELPER)));
            assert_eq!(record["action"], action);
            assert_eq!(record["runtime"], json!(runtime.unwrap_or(Path::new(""))));
        }
    }
}

#[test]
fn selected_phase_helpers_preparation_and_descendants_keep_the_release() {
    let f = Fixture::new();
    let steps = [
        (
            "step-00-workflow-preparation",
            "workflow_prep_banner_step.sh",
        ),
        (
            "step-00a-identity-preflight",
            "workflow_identity_preflight.sh",
        ),
        (
            "step-03c-issue-claim-check",
            "workflow_issue_claim_check.sh",
        ),
    ];
    for root in [&f.first, &f.second] {
        for (_, helper) in steps {
            let source = if helper == "workflow_prep_banner_step.sh" {
                fs::read_to_string(
                    Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join("../../amplifier-bundle/tools/workflow_prep_banner_step.sh"),
                )
                .unwrap()
            } else {
                "printf '{\"helper\":\"%s\"}\\n' \"$0\" > \"$AMPLIHACK_HELPER_RECORD\"\n".into()
            };
            fs::write(root.join("amplifier-bundle/tools").join(helper), source).unwrap();
        }
        fs::write(
            root.join("amplifier-bundle/tools/workflow_plan_banner.sh"),
            "printf '{\"helper\":\"%s\"}\\n' \"$0\" > \"$AMPLIHACK_HELPER_RECORD\"\n",
        )
        .unwrap();
    }
    f.publish_second();
    for root in [&f.first, &f.second] {
        for (step, helper) in steps {
            let output = f.run_recipe("workflow-prep", step, root, None);
            assert!(output.status.success(), "{output:?}");
            let record: Value = serde_json::from_slice(&fs::read(&f.record).unwrap()).unwrap();
            let called = if helper == "workflow_prep_banner_step.sh" {
                "workflow_plan_banner.sh"
            } else {
                helper
            };
            assert_eq!(
                record["helper"],
                json!(root.join("amplifier-bundle/tools").join(called))
            );
        }
    }
    fs::remove_file(
        f.first
            .join("amplifier-bundle/tools/workflow_prep_banner_step.sh"),
    )
    .unwrap();
    fs::remove_file(&f.record).unwrap();
    let output = f.run_recipe("workflow-prep", steps[0].0, &f.first, None);
    assert_eq!(output.status.code(), Some(2));
    assert!(!f.record.exists());
}

#[test]
fn selected_phase_helpers_worktree_does_not_replace_incomplete_selected_tools() {
    let f = Fixture::new();
    let output = amplihack_git::command()
        .args(["init", "--quiet"])
        .arg(&f.home)
        .env_clear()
        .env("HOME", &f.home)
        .env("PATH", std::env::var_os("PATH").unwrap())
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let checkout_tools = f.home.join("amplifier-bundle/tools");
    fs::create_dir_all(&checkout_tools).unwrap();
    // The checkout provides a complete fallback tier. An incomplete selected
    // release must still be used exclusively.
    let tools = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../amplifier-bundle/tools");
    for entry in fs::read_dir(tools).unwrap() {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_file() {
            fs::copy(entry.path(), checkout_tools.join(entry.file_name())).unwrap();
        }
    }
    let helper = "workflow_worktree_lock.sh";
    let record = "worktree_lock_acquire() { printf '{\"helper\":\"%s\"}\\n' \"${BASH_SOURCE[0]}\" > \"$AMPLIHACK_HELPER_RECORD\"; return 1; }\n";
    fs::write(checkout_tools.join(helper), record).unwrap();
    for root in [&f.first, &f.second] {
        fs::write(root.join("amplifier-bundle/tools").join(helper), record).unwrap();
    }
    f.publish_second();
    for root in [&f.first, &f.second] {
        let output = f.run_recipe("workflow-worktree", "step-04-setup-worktree", root, None);
        assert_eq!(output.status.code(), Some(1));
        let record: Value = serde_json::from_slice(&fs::read(&f.record).unwrap()).unwrap();
        assert_eq!(
            record["helper"],
            json!(root.join("amplifier-bundle/tools").join(helper))
        );
    }
    fs::remove_file(f.first.join("amplifier-bundle/tools").join(helper)).unwrap();
    fs::remove_file(&f.record).unwrap();
    let output = f.run_recipe(
        "workflow-worktree",
        "step-04-setup-worktree",
        &f.first,
        None,
    );
    assert_eq!(output.status.code(), Some(1));
    assert!(!f.record.exists());
}

#[test]
fn selected_phase_helpers_later_phases_and_routing_use_only_selected_tools() {
    let f = Fixture::new();
    let cases = [
        (
            "workflow-design",
            "step-06b-checkpoint-doc-review",
            "workflow_context.sh",
        ),
        (
            "workflow-terminal-adjudication",
            "collect-terminal-adjudication-evidence",
            "workflow_terminal_evidence.sh",
        ),
        (
            "workflow-finalization-assessment",
            "read-worktree-after-assessment",
            "workflow_agentic_finalization.sh",
        ),
        (
            "workflow-publish",
            "step-14b-sync-lockfile",
            "publish_sync_lockfile_step.sh",
        ),
        (
            "smart-execute-routing",
            "derive-recursion-guard",
            "smart_recursion_guard_step.sh",
        ),
        (
            "consensus-workflow",
            "validate-criticality-input",
            "recipe_context_value.sh",
        ),
        (
            "quick-change",
            "quick-change-record-base",
            "quick_change_common.sh",
        ),
    ];
    let checkout_tools = f.home.join("amplifier-bundle/tools");
    fs::create_dir_all(&checkout_tools).unwrap();
    let record = "printf '{\"helper\":\"%s\"}\\n' \"${BASH_SOURCE[0]}\" > \"$AMPLIHACK_HELPER_RECORD\"; exit 42\n";
    for (_, _, helper) in cases {
        for tools in [
            f.first.join("amplifier-bundle/tools"),
            f.second.join("amplifier-bundle/tools"),
            checkout_tools.clone(),
        ] {
            fs::write(tools.join(helper), record).unwrap();
        }
    }
    f.publish_second();
    for (recipe, step, helper) in cases {
        for root in [&f.first, &f.second] {
            let output = f.run_recipe(recipe, step, root, None);
            assert_eq!(
                output.status.code(),
                Some(42),
                "{recipe}/{step}: {output:?}"
            );
            let record: Value = serde_json::from_slice(&fs::read(&f.record).unwrap()).unwrap();
            assert_eq!(
                record["helper"],
                json!(root.join("amplifier-bundle/tools").join(helper))
            );
        }
        fs::remove_file(f.first.join("amplifier-bundle/tools").join(helper)).unwrap();
        fs::remove_file(&f.record).unwrap();
        let output = f.run_recipe(recipe, step, &f.first, None);
        assert_ne!(
            output.status.code(),
            Some(42),
            "{recipe}/{step}: {output:?}"
        );
        assert!(!f.record.exists(), "{recipe}/{step}: {output:?}");
    }
}

#[test]
fn selected_phase_helpers_extracted_finalization_uses_its_selected_descendant() {
    let f = Fixture::new();
    let helper = "workflow_agentic_finalization.sh";
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../amplifier-bundle/tools/finalize_workflow_complete_step.sh");
    for root in [&f.first, &f.second] {
        fs::copy(
            &source,
            root.join("amplifier-bundle/tools/finalize_workflow_complete_step.sh"),
        )
        .unwrap();
        fs::write(
            root.join("amplifier-bundle/tools").join(helper),
            "printf '{\"helper\":\"%s\"}\\n' \"$0\" > \"$AMPLIHACK_HELPER_RECORD\"\n",
        )
        .unwrap();
    }
    f.publish_second();
    for root in [&f.first, &f.second] {
        let output = f.run_recipe("workflow-finalize", "workflow-complete", root, None);
        assert!(output.status.success(), "{output:?}");
        let record: Value = serde_json::from_slice(&fs::read(&f.record).unwrap()).unwrap();
        assert_eq!(
            record["helper"],
            json!(root.join("amplifier-bundle/tools").join(helper))
        );
    }
    fs::remove_file(f.first.join("amplifier-bundle/tools").join(helper)).unwrap();
    fs::remove_file(&f.record).unwrap();
    let output = f.run_recipe("workflow-finalize", "workflow-complete", &f.first, None);
    assert_eq!(output.status.code(), Some(2));
    assert!(!f.record.exists());
}

#[test]
fn workflow_build_helpers_keep_the_selected_release_after_publication_changes() {
    let f = Fixture::new();
    f.assert_calls(&f.first, None);
    f.publish_second();
    f.assert_calls(&f.first, None);
    f.assert_calls(&f.second, None);
    // An independently configured runtime home remains visible to helpers.
    f.assert_calls(&f.first, Some(f.home.join(".amplihack").as_path()));
}

#[test]
fn missing_selected_build_helper_does_not_use_the_published_copy() {
    let f = Fixture::new();
    f.publish_second();
    fs::remove_file(f.first.join(HELPER)).unwrap();
    for step in STEPS {
        let output = f.run(step, &f.first, Some(&f.home.join(".amplihack")));
        assert!(!output.status.success());
        assert!(!f.record.exists());
    }
}

#[test]
fn selected_build_helper_symlinks_remain_rejected() {
    let f = Fixture::new();
    fs::remove_file(f.first.join(HELPER)).unwrap();
    symlink(f.second.join(HELPER), f.first.join(HELPER)).unwrap();
    for step in STEPS {
        let output = f.run(step, &f.first, None);
        assert!(!output.status.success());
        assert!(!f.record.exists());
    }
}
