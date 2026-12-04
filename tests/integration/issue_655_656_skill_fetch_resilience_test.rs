//! Workflow invocation documentation and recoverable workspace diagnostics.
//! Preparation fixtures use temporary bare remotes and sparse tracking refs.

use std::fs;
use std::path::PathBuf;

// ---------------------------------------------------------------------------
// Path helpers
// ---------------------------------------------------------------------------

fn workspace_root() -> PathBuf {
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.pop(); // bins/amplihack -> bins
    p.pop(); // bins -> workspace root
    p
}

fn skill_md_path() -> PathBuf {
    workspace_root().join("docs/claude/skills/default-workflow/SKILL.md")
}

// ===========================================================================
// Issue #655: SKILL.md — no stale Python recipe instructions
// ===========================================================================

#[test]
fn skill_md_does_not_contain_run_recipe_by_name() {
    let content =
        fs::read_to_string(skill_md_path()).unwrap_or_else(|e| panic!("read SKILL.md: {e}"));

    assert!(
        !content.contains("run_recipe_by_name"),
        "SKILL.md must not reference the legacy Python function 'run_recipe_by_name'. \
         Agents encountering this will waste turns searching for a nonexistent Python package. \
         Use 'amplihack recipe run default-workflow' instead. (Issue #655)"
    );
}

#[test]
fn skill_md_does_not_contain_python3_dash_c() {
    let content =
        fs::read_to_string(skill_md_path()).unwrap_or_else(|e| panic!("read SKILL.md: {e}"));

    assert!(
        !content.contains("python3 -c"),
        "SKILL.md must not contain 'python3 -c' invocations. \
         The recipe runner is a Rust binary, not Python. (Issue #655)"
    );
}

#[test]
fn skill_md_does_not_contain_from_amplihack_import() {
    let content =
        fs::read_to_string(skill_md_path()).unwrap_or_else(|e| panic!("read SKILL.md: {e}"));

    assert!(
        !content.contains("from amplihack"),
        "SKILL.md must not contain 'from amplihack' Python import statements. \
         The recipe runner is a Rust binary. (Issue #655)"
    );
}

#[test]
fn skill_md_contains_amplihack_recipe_run_invocation() {
    let content =
        fs::read_to_string(skill_md_path()).unwrap_or_else(|e| panic!("read SKILL.md: {e}"));

    assert!(
        content.contains("amplihack recipe run default-workflow"),
        "SKILL.md must document the Rust CLI invocation: \
         'amplihack recipe run default-workflow'. (Issue #655)"
    );
}

#[test]
fn skill_md_contains_dash_c_context_syntax() {
    // The Rust CLI uses `-c key=value` for context variables
    let content =
        fs::read_to_string(skill_md_path()).unwrap_or_else(|e| panic!("read SKILL.md: {e}"));

    assert!(
        content.contains("-c task_description="),
        "SKILL.md must show the '-c task_description=' context variable syntax \
         for the Rust CLI recipe runner. (Issue #655)"
    );
}

#[test]
fn skill_md_contains_repo_path_context_variable() {
    let content =
        fs::read_to_string(skill_md_path()).unwrap_or_else(|e| panic!("read SKILL.md: {e}"));

    assert!(
        content.contains("repo_path="),
        "SKILL.md must show the 'repo_path=' context variable for the Rust CLI. (Issue #655)"
    );
}

fn run_preparation_scenario(scenario: &str) {
    let output = std::process::Command::new("bash")
        .arg(
            workspace_root()
                .join("amplifier-bundle/recipes/tests/test-workspace-preparation-diagnostics.sh"),
        )
        .args(["true", scenario])
        .env_remove("AMPLIHACK_HOME")
        .env_remove("CODEX_HOME")
        .output()
        .expect("run preparation recovery fixture");
    assert!(
        output.status.success(),
        "preparation recovery failed; stdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn step01_prepares_with_an_unavailable_remote() {
    run_preparation_scenario("unavailable");
}

#[test]
fn step01_keeps_credential_remote_private() {
    run_preparation_scenario("credential-remote");
}

#[test]
fn step01_keeps_legacy_credential_remote_private() {
    run_preparation_scenario("legacy-credential-remote");
}

#[test]
fn step01_continues_to_branch_after_status_failure() {
    run_preparation_scenario("failed-status");
}

// ===========================================================================
// Cross-cutting: SKILL.md documents the resilience pattern
// ===========================================================================

#[test]
fn skill_md_documents_git_fetch_resilience() {
    let content =
        fs::read_to_string(skill_md_path()).unwrap_or_else(|e| panic!("read SKILL.md: {e}"));

    assert!(
        content.contains("Git Fetch") || content.contains("git fetch"),
        "SKILL.md Known Failure Points section must document the git fetch \
         credential failure resilience pattern. (Issue #656 documentation)"
    );
}

#[test]
fn skill_md_mentions_ado_in_failure_points() {
    let content =
        fs::read_to_string(skill_md_path()).unwrap_or_else(|e| panic!("read SKILL.md: {e}"));

    let mentions_ado = content.contains("Azure DevOps")
        || content.contains("dev.azure.com")
        || content.contains("ADO");

    assert!(
        mentions_ado,
        "SKILL.md must mention Azure DevOps / ADO remotes in the Known Failure Points \
         section as the primary trigger for git fetch credential failures. (Issue #656)"
    );
}
