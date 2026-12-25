//! TDD-red contracts for workflow publish idempotency.
//!
//! These tests describe the publish behavior required before implementation:
//! no duplicate PRs, no empty PRs, and clean terminal success for already
//! handled branch states.

use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::process::{Command, Output};

use serde_yaml::Value;
use tempfile::TempDir;

fn workspace_root() -> PathBuf {
    let mut path = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    path.pop();
    path.pop();
    path
}

fn load_publish_recipe() -> Value {
    let path = workspace_root()
        .join("amplifier-bundle")
        .join("recipes")
        .join("workflow-publish.yaml");
    let text = fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    serde_yaml::from_str(&text).unwrap_or_else(|e| panic!("parse {}: {e}", path.display()))
}

fn helper_text(name: &str) -> String {
    let path = workspace_root()
        .join("amplifier-bundle")
        .join("tools")
        .join(name);
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

fn workspace_helper_path(name: &str) -> PathBuf {
    workspace_root()
        .join("amplifier-bundle")
        .join("tools")
        .join(name)
}

fn write_file(path: &Path, content: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap_or_else(|e| panic!("create {}: {e}", parent.display()));
    }
    fs::write(path, content).unwrap_or_else(|e| panic!("write {}: {e}", path.display()));
}

fn make_executable(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o755))
            .unwrap_or_else(|e| panic!("chmod {}: {e}", path.display()));
    }
}

fn run_cmd(dir: &Path, program: &str, args: &[&str]) {
    let output = Command::new(program)
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap_or_else(|e| panic!("run {program} {args:?} in {}: {e}", dir.display()));
    assert!(
        output.status.success(),
        "command failed: {program} {args:?}\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn step<'a>(recipe: &'a Value, id: &str) -> &'a Value {
    recipe
        .get("steps")
        .and_then(Value::as_sequence)
        .expect("recipe must contain top-level steps")
        .iter()
        .find(|step| step.get("id").and_then(Value::as_str) == Some(id))
        .unwrap_or_else(|| panic!("missing recipe step {id}"))
}

/// The shell a step runs. Issue #1619: a body extracted into
/// `amplifier-bundle/tools/` for the brick budget is followed, so these
/// assertions read the step's real requirements and not its six-line lookup.
fn step_command(recipe: &Value, id: &str) -> String {
    crate::recipe_step_body::resolved(
        step(recipe, id)
            .get("command")
            .and_then(Value::as_str)
            .unwrap_or_else(|| panic!("step {id} must be a bash command step")),
    )
}

#[test]
fn publish_step_emits_structured_terminal_outcome_for_idempotent_states() {
    let recipe = load_publish_recipe();
    let publish_step = step(&recipe, "step-16-create-draft-pr");

    assert_eq!(
        publish_step.get("parse_json").and_then(Value::as_bool),
        Some(true),
        "step-16 must emit structured JSON so downstream steps can distinguish created, existing, merged, no-diff, and skipped states"
    );
    assert_eq!(
        publish_step.get("output").and_then(Value::as_str),
        Some("pr_publish_result"),
        "step-16 output must be a structured publish result, not only a raw PR URL"
    );
}

#[test]
fn publish_checks_branch_diff_and_all_pr_states_before_creating_pr() {
    let recipe = load_publish_recipe();
    let command = step_command(&recipe, "step-16-create-draft-pr");

    for required in [
        "--state all",
        "gh pr view",
        "headRefName",
        "headRefOid",
        "mergedAt",
        "git diff --quiet",
        "no-diff",
        "existing-open-pr",
        "already-merged",
        "closed-after-merge",
        "closed-unmerged-with-diff",
    ] {
        assert!(
            command.contains(required),
            "publish must classify branch diff and all PR terminal states before creating a PR; missing `{required}`"
        );
    }
}

#[test]
fn publish_never_invokes_create_for_no_diff_or_existing_pr_states() {
    let recipe = load_publish_recipe();
    let command = step_command(&recipe, "step-16-create-draft-pr");

    let create_position = command
        .rfind("gh_pr_create_with_retry")
        .or_else(|| command.rfind("gh pr create"))
        .expect("publish step must still create PRs for the create-new-pr state");
    let guard_position = command
        .find("PUBLISH_STATE")
        .expect("publish step must compute a PUBLISH_STATE before PR creation");

    assert!(
        guard_position < create_position,
        "PUBLISH_STATE classification must happen before the first gh pr create invocation"
    );

    for terminal in ["no-diff", "existing-open-pr", "already-merged"] {
        assert!(
            command.contains(&format!("PUBLISH_STATE=\"{terminal}\""))
                || command.contains(&format!("PUBLISH_STATE='{terminal}'")),
            "terminal state `{terminal}` must return before PR creation"
        );
    }
}

#[test]
fn publish_retries_all_github_pr_metadata_and_mutation_calls() {
    let command = helper_text("workflow_publish_pr.sh");

    for required in [
        "workflow_gh_retry.sh",
        "_gh_retry_core",
        "classify_gh_error",
        "gh_pr_list_with_retry",
        "gh_pr_view_with_retry",
        "gh_pr_create_with_retry",
        "retrying (${attempt}/3)",
        "refusing to risk duplicate PR creation",
    ] {
        assert!(
            command.contains(required),
            "publish helper contract must include resilient GitHub call handling; missing `{required}`"
        );
    }

    assert!(
        !command.contains("VIEW_JSON=\"$(gh pr view"),
        "publish helper must not inspect existing PRs with a raw gh pr view call"
    );
}

#[test]
fn publish_helper_discovers_prs_with_exact_identity_validation() {
    let command = helper_text("workflow_publish_pr.sh");

    for required in [
        "--head \"$CURRENT_BRANCH\"",
        "baseRefName",
        "headRefName",
        "headRefOid",
        "headRepositoryOwner",
        "headRepository",
        "isCrossRepository",
        "workflow_pr_scope.sh",
        "scoped_pr_lookup",
        "parse_github_repo_identity",
        "scoped PR lookup failed",
    ] {
        assert!(
            command.contains(required),
            "publish helper must validate exact PR identity before trusting an existing PR; missing `{required}`"
        );
    }

    assert!(
        !command.contains("test(\"issue-$ISSUE_NUM\")")
            && !command.contains("test(\\\"issue-$ISSUE_NUM"),
        "publish helper must not use broad issue-number PR fallback matching"
    );
    assert!(
        !command.contains("baseRepository"),
        "publish helper must request only gh-supported fields; gh pr list/view do not support baseRepository"
    );
}

#[test]
fn publish_treats_non_github_hosts_as_structured_successful_skip() {
    let recipe = load_publish_recipe();
    let command = step_command(&recipe, "step-16-create-draft-pr");

    assert!(
        command.contains("non-github") && command.contains("terminal_status"),
        "non-GitHub hosts must emit a structured successful skip instead of an empty PR URL"
    );
    assert!(
        !command.contains("printf ''"),
        "non-GitHub skip must not be represented as an empty string output"
    );
}

#[test]
fn publish_commit_push_redacts_pull_and_push_failure_output() {
    let fixture = crate::isolated_amplihack::private_env_in(std::env::temp_dir());
    let output = fixture
        .command("bash")
        .arg(
            workspace_root()
                .join("amplifier-bundle/recipes/tests/test-publication-fetch-diagnostics.sh"),
        )
        .env_remove("AMPLIHACK_HOME")
        .env_remove("CODEX_HOME")
        .output()
        .expect("run publication diagnostics fixture");
    assert!(
        output.status.success(),
        "publication diagnostics fixture failed\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn publish_helper_fails_dirty_no_diff_instead_of_terminal_success() {
    let tmp = TempDir::new().expect("tempdir");
    let repo = tmp.path().join("repo");
    fs::create_dir(&repo).expect("create repo");
    run_cmd(&repo, "git", &["init", "-b", "main"]);
    run_cmd(&repo, "git", &["config", "user.email", "test@example.com"]);
    run_cmd(&repo, "git", &["config", "user.name", "Workflow Test"]);
    write_file(&repo.join("README.md"), "base\n");
    run_cmd(&repo, "git", &["add", "README.md"]);
    run_cmd(&repo, "git", &["commit", "-m", "base"]);
    run_cmd(
        &repo,
        "git",
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/owner/repo.git",
        ],
    );
    run_cmd(
        &repo,
        "git",
        &["update-ref", "refs/remotes/origin/main", "main"],
    );
    write_file(&repo.join("dirty.txt"), "uncommitted\n");

    let bin_dir = tmp.path().join("bin");
    fs::create_dir_all(&bin_dir).expect("create bin dir");
    let gh = bin_dir.join("gh");
    write_file(
        &gh,
        r#"#!/usr/bin/env bash
set -euo pipefail
echo "gh must not be called before dirty worktree failure: $*" >&2
exit 77
"#,
    );
    make_executable(&gh);

    // The fixture's branch is `main` and so is its base. An inherited
    // `RECIPE_VAR_base_branch` (every recipe step exports one, and this test
    // also runs from the pre-push hook of a workflow run) would make
    // `resolve_pr_base_ref` reject the base as the branch being delivered and
    // abort before the dirty-worktree check, with nothing on stdout. Clear the
    // environment and name what the helper needs, as the other helper
    // invocation in this file does.
    let old_path = std::env::var("PATH").unwrap_or_default();
    let mut cmd = Command::new("bash");
    cmd.arg(workspace_helper_path("workflow_publish_pr.sh"))
        .current_dir(&repo)
        .env_clear()
        .env("PATH", format!("{}:{old_path}", bin_dir.display()))
        .env("HOME", tmp.path())
        .env("TMPDIR", tmp.path())
        .env("REMOTE_HOST_TYPE", "github")
        .env("ISSUE_NUMBER", "7")
        .env(
            "WORKFLOW_RUNTIME_ARTIFACT_HELPER",
            workspace_helper_path("workflow_runtime_artifacts.sh"),
        );
    // The script runs `git remote set-head origin -a` against a github.com
    // origin; env_clear() dropped the [env] prompt suppressors (#1764).
    crate::isolated_amplihack::no_git_prompt(&mut cmd);
    let output = cmd.output().expect("run workflow_publish_pr.sh");

    assert!(
        !output.status.success(),
        "dirty no-diff worktree must fail instead of producing NO_DIFF_SUCCESS\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains(r#""state":"FAILED_DIRTY_WORKTREE""#),
        "publish helper must emit structured dirty-worktree failure, stdout:\n{stdout}"
    );
    assert!(
        !stdout.contains("NO_DIFF_SUCCESS"),
        "dirty worktree must not be represented as no-diff success, stdout:\n{stdout}"
    );
}

/// Run step-15 in a task worktree of an already-pushed `feature` branch, with
/// `new_file` added to it first. Returns the output and the worktree.
fn run_step15(new_file: Option<&str>, extra: &[(&str, &str)]) -> (Output, TempDir) {
    let recipe = load_publish_recipe();
    let command = step_command(&recipe, "step-15-commit-push");
    let tmp = TempDir::new().expect("tempdir");
    let origin = tmp.path().join("origin.git");
    let repo = tmp.path().join("repo");

    run_cmd(
        tmp.path(),
        "git",
        &["init", "--bare", origin.to_str().unwrap()],
    );
    run_cmd(
        tmp.path(),
        "git",
        &["clone", origin.to_str().unwrap(), repo.to_str().unwrap()],
    );
    run_cmd(&repo, "git", &["switch", "-c", "main"]);
    run_cmd(&repo, "git", &["config", "user.email", "test@example.com"]);
    run_cmd(&repo, "git", &["config", "user.name", "Workflow Test"]);
    write_file(&repo.join("README.md"), "base\n");
    run_cmd(&repo, "git", &["add", "README.md"]);
    run_cmd(&repo, "git", &["commit", "-m", "base"]);
    run_cmd(&repo, "git", &["push", "-u", "origin", "main"]);
    run_cmd(&repo, "git", &["switch", "-c", "feature"]);
    write_file(&repo.join("feature.txt"), "feature\n");
    run_cmd(&repo, "git", &["add", "feature.txt"]);
    run_cmd(&repo, "git", &["commit", "-m", "feature"]);
    run_cmd(&repo, "git", &["push", "-u", "origin", "feature"]);
    // Step 15 commits only at the top of a linked task worktree (#1528).
    run_cmd(&repo, "git", &["switch", "main"]);
    let worktree = tmp.path().join("worktree");
    run_cmd(
        &repo,
        "git",
        &["worktree", "add", worktree.to_str().unwrap(), "feature"],
    );

    if let Some(file) = new_file {
        write_file(&worktree.join(file), "new\n");
    }

    let fixture = crate::isolated_amplihack::private_env_in(std::env::temp_dir());
    let output = fixture
        .command("bash")
        .arg("-c")
        .arg(command)
        .current_dir(&worktree)
        .env("PATH", crate::amplihack_path::path_with_amplihack_bin())
        .env("AMPLIHACK_SKIP_AUTO_INSTALL", "1")
        // step-15 runs worktree_setup_path.sh from the bundle, AMPLIHACK_HOME first.
        .env("AMPLIHACK_HOME", workspace_root())
        .env("WORKTREE_SETUP_WORKTREE_PATH", &worktree)
        .env(
            "RECIPE_VAR_worktree_setup",
            serde_json::json!({ "worktree_path": worktree.to_string_lossy() }).to_string(),
        )
        .env("RECIPE_VAR_worktree_setup__worktree_path", tmp.path()) // deliberately stale (#1561)
        .env(
            "WORKFLOW_RUNTIME_ARTIFACT_HELPER",
            workspace_helper_path("workflow_runtime_artifacts.sh"),
        )
        .env("TASK_DESCRIPTION", "publish existing feature branch")
        .env("ISSUE_NUMBER", "7")
        .env("REMOTE_HOST_TYPE", "github")
        .envs(extra.iter().copied())
        .output()
        .expect("run step-15 commit-push command");

    (output, tmp)
}

#[test]
fn commit_push_marks_already_pushed_branch_as_publishable() {
    let (output, _tmp) = run_step15(None, &[]);
    assert!(
        output.status.success(),
        "already-pushed branch must continue to PR publication\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains(r#""pushed":"true""#) && stdout.contains(r#""reason":"already-pushed""#),
        "step-15 must mark already-pushed work as publishable, stdout:\n{stdout}"
    );
}

/// #1603: the commit message of a run whose issue was a bare pick refers to
/// the issue without closing it.
#[test]
fn commit_message_only_refers_to_a_bare_picked_issue() {
    let (output, tmp) = run_step15(
        Some("more.txt"),
        &[(
            "RECIPE_VAR_issue_creation",
            "https://github.com/owner/repo/issues/7\ntracking_issue_kind=bare",
        )],
    );
    let message = amplihack_git::command()
        .args(["log", "-1", "--format=%B"])
        .current_dir(tmp.path().join("worktree"))
        .output()
        .expect("git log");
    let message = String::from_utf8_lossy(&message.stdout).into_owned();
    assert!(
        message.contains("Refs #7") && !message.contains("Closes"),
        "{message}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Run `workflow_publish_pr.sh` on a feature branch with a `gh` stub that
/// finds no PR, saves the `--body-file` of `pr create` and prints a PR URL.
/// Returns the saved body. The environment is cleared apart from `extra`, so
/// nothing from the calling shell (or a parent recipe run) reaches the tool.
fn created_pr_body(extra: &[(&str, &str)]) -> String {
    let tmp = TempDir::new().expect("tempdir");
    let repo = tmp.path().join("repo");
    fs::create_dir(&repo).expect("create repo");
    run_cmd(&repo, "git", &["init", "-b", "main"]);
    run_cmd(&repo, "git", &["config", "user.email", "test@example.com"]);
    run_cmd(&repo, "git", &["config", "user.name", "Workflow Test"]);
    write_file(&repo.join("README.md"), "base\n");
    run_cmd(&repo, "git", &["add", "README.md"]);
    run_cmd(&repo, "git", &["commit", "-m", "base"]);
    run_cmd(
        &repo,
        "git",
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/owner/repo.git",
        ],
    );
    run_cmd(
        &repo,
        "git",
        &["update-ref", "refs/remotes/origin/main", "main"],
    );
    run_cmd(&repo, "git", &["switch", "-c", "feat/issue-7-body"]);
    write_file(&repo.join("feature.txt"), "feature\n");
    run_cmd(&repo, "git", &["add", "feature.txt"]);
    run_cmd(&repo, "git", &["commit", "-m", "feature work"]);

    let bin_dir = tmp.path().join("bin");
    let saved = tmp.path().join("pr-body.md");
    let gh = bin_dir.join("gh");
    fs::create_dir_all(&bin_dir).unwrap_or_else(|e| panic!("create {}: {e}", bin_dir.display()));
    // No write descriptor in this process, so no ETXTBSY (#3699).
    crate::exec_stub::write_executable(
        &gh,
        format!(
            r#"#!/usr/bin/env bash
set -uo pipefail
case "${{1:-}} ${{2:-}}" in
  "pr list") printf '[]\n' ;;
  "pr create")
    while [ "$#" -gt 0 ]; do
      [ "$1" = "--body-file" ] && cp "$2" {saved:?}
      shift
    done
    echo "https://github.com/owner/repo/pull/99"
    ;;
  *) exit 0 ;;
esac
"#,
            saved = saved.display().to_string()
        ),
        0o755,
    );

    let old_path = std::env::var("PATH").unwrap_or_default();
    let mut cmd = Command::new("bash");
    cmd.arg(workspace_helper_path("workflow_publish_pr.sh"))
        .current_dir(&repo)
        .env_clear()
        .env("PATH", format!("{}:{old_path}", bin_dir.display()))
        .env("HOME", tmp.path())
        .env("TMPDIR", tmp.path())
        .env("REMOTE_HOST_TYPE", "github")
        .env("ISSUE_NUMBER", "7")
        .env(
            "WORKFLOW_RUNTIME_ARTIFACT_HELPER",
            workspace_helper_path("workflow_runtime_artifacts.sh"),
        );
    // The script runs `git remote set-head origin -a` against a github.com
    // origin; env_clear() dropped the [env] prompt suppressors (#1764).
    crate::isolated_amplihack::no_git_prompt(&mut cmd);
    for (k, v) in extra {
        cmd.env(k, v);
    }
    let output = cmd.output().expect("run workflow_publish_pr.sh");
    fs::read_to_string(&saved).unwrap_or_else(|_| {
        panic!(
            "gh pr create was not called with --body-file\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    })
}

/// #1603: a tracking issue picked from a bare `#N` in the task is linked with
/// `Refs`, so merging does not close an issue the task only mentioned.
#[test]
fn pr_body_only_refers_to_a_bare_picked_issue() {
    let body = created_pr_body(&[(
        "RECIPE_VAR_issue_creation",
        "https://github.com/owner/repo/issues/7\ntracking_issue_kind=bare",
    )]);
    assert!(body.contains("Refs #7"), "{body}");
    assert!(!body.contains("Closes #7"), "{body}");
}

/// #1684: `local_testing_gate` and `precommit_results` are parse_json outputs,
/// which the runner exports only as `RECIPE_VAR_<key>`. A bare
/// `LOCAL_TESTING_GATE` / `PRECOMMIT_RESULTS` is never this run's value, only
/// whatever a parent run or shell left behind, so step-16 must not put it in
/// the PR body.
#[test]
fn publish_pr_body_validation_reads_recipe_var_not_bare_names() {
    let stale = [
        ("LOCAL_TESTING_GATE", "STALE-BARE-GATE"),
        ("local_testing_gate", "STALE-LOWER-GATE"),
        ("PRECOMMIT_RESULTS", "STALE-BARE-PRECOMMIT"),
        ("precommit_results", "STALE-LOWER-PRECOMMIT"),
    ];

    let mut with_gate = stale.to_vec();
    with_gate.push(("RECIPE_VAR_local_testing_gate", "THIS-RUN-GATE"));
    with_gate.push(("RECIPE_VAR_precommit_results", "THIS-RUN-PRECOMMIT"));
    let body = created_pr_body(&with_gate);
    assert!(body.contains("THIS-RUN-GATE"), "body:\n{body}");
    assert!(
        !body.contains("STALE-"),
        "a stale bare value reached the PR body:\n{body}"
    );

    let mut precommit_only = stale.to_vec();
    precommit_only.push(("RECIPE_VAR_precommit_results", "THIS-RUN-PRECOMMIT"));
    let body = created_pr_body(&precommit_only);
    assert!(body.contains("THIS-RUN-PRECOMMIT"), "body:\n{body}");
    assert!(
        !body.contains("STALE-"),
        "a stale bare value reached the PR body:\n{body}"
    );

    let body = created_pr_body(&stale);
    assert!(
        body.contains("no structured step-13 output was available"),
        "body:\n{body}"
    );
    assert!(
        !body.contains("STALE-"),
        "a stale bare value reached the PR body:\n{body}"
    );
}
