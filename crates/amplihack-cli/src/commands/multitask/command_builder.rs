//! Deterministic command and launcher-script construction for multitask workstreams.

use super::models::{Workstream, WorkstreamScope};
use super::process_scope::normalize_path;
use super::utils::rand_u32;
use amplihack_types::workflow;
use amplihack_workflows::remote_repository::{
    github_repository_from_remote_url, redact_remote_url,
};
use anyhow::{Result, bail};
use chrono::Utc;
use std::collections::HashMap;
use std::ffi::OsString;
use tracing::warn;

/// Valid delegate commands for subprocess execution: one per allowlisted
/// agent binary (`amplihack_utils::agent_binary::ALLOWED_BINARIES`).
pub(super) const VALID_DELEGATES: &[&str] = &[
    "amplihack agy",
    "amplihack amplifier",
    "amplihack claude",
    "amplihack codex",
    "amplihack copilot",
    "amplihack gemini",
];

/// Detect which delegate command to use from the environment.
///
/// Issue #1983: a workstream runs on the CLI of the session that started it.
/// `AMPLIHACK_DELEGATE` is an explicit choice and wins when valid; otherwise
/// the delegate is `amplihack <binary>` for the binary the shared resolver
/// names, never a fixed `amplihack claude`.
pub(super) fn detect_delegate() -> String {
    delegate_for(
        std::env::var("AMPLIHACK_DELEGATE").ok().as_deref(),
        &crate::env_builder::active_agent_binary(),
    )
}

/// The rule behind [`detect_delegate`], with its inputs passed in so it is
/// testable without changing the process environment.
pub(super) fn delegate_for(requested: Option<&str>, active_binary: &str) -> String {
    if let Some(delegate) = requested {
        if VALID_DELEGATES.contains(&delegate) {
            return delegate.to_string();
        }
        warn!("AMPLIHACK_DELEGATE={delegate:?} is not valid. Using the active agent binary.");
    }
    let resolved = format!("amplihack {active_binary}");
    if VALID_DELEGATES.contains(&resolved.as_str()) {
        resolved
    } else {
        // `active_agent_binary` only returns allowlisted names, so this is
        // reached only if the two lists drift apart.
        format!(
            "amplihack {}",
            amplihack_utils::agent_binary::DEFAULT_BINARY
        )
    }
}

/// The arguments after `--` that make `delegate` run `prompt` once,
/// non-interactively: `-p` for claude and copilot, `exec` for codex and `run`
/// for amplifier, as the launcher's prompt delivery does
/// (`amplihack_launcher::prompt_delivery::add_prompt_prefix_args`).
pub(super) fn delegate_prompt_verb(delegate: &str) -> &'static str {
    match delegate {
        "amplihack codex" => "exec",
        "amplihack amplifier" => "run",
        _ => "-p",
    }
}

/// How the classic-mode prompt points `delegate` at the task file.
///
/// `@TASK.md` is Claude Code's file mention: claude attaches the file's
/// contents to the prompt. `codex exec`, `amplifier run` and copilot's `-p`
/// take the prompt as plain text, so for them `@TASK.md` would arrive as a
/// literal string. They get a plain instruction to read the file instead; the
/// script `cd`s into the workstream directory, where `TASK.md` is written.
pub(super) fn delegate_task_reference(delegate: &str) -> &'static str {
    match delegate {
        "amplihack claude" => "@TASK.md",
        _ => "Read TASK.md in the current directory and execute the task it describes.",
    }
}

/// The scope's repository is `owner/repo` for a GitHub origin (issue #1642).
/// Any other URL is stored with its userinfo, which may be a token, redacted;
/// a local path is stored as is.
pub(super) fn populate_workstream_scope(ws: &mut Workstream, repo_url: &str, base_ref: &str) {
    let repository =
        github_repository_from_remote_url(repo_url).unwrap_or_else(|| redact_remote_url(repo_url));
    let repo_root = normalize_path(&ws.work_dir);
    let tree_id =
        std::env::var("AMPLIHACK_TREE_ID").unwrap_or_else(|_| format!("{:08x}", rand_u32()));
    let recipe_run_id =
        std::env::var("AMPLIHACK_RECIPE_RUN_ID").unwrap_or_else(|_| tree_id.clone());
    let issue_id = ws.issue.to_string();
    ws.workstream_scope = WorkstreamScope {
        repository,
        repo_root: repo_root.clone(),
        workdir: repo_root,
        branch: ws.branch.clone(),
        base_ref: base_ref.to_string(),
        issue_id: issue_id.clone(),
        work_item_id: issue_id,
        recipe: ws.recipe.clone(),
        recipe_run_id,
        tree_id,
        workstream_id: format!("ws-{}", ws.issue),
        expected_title_prefix: ws.description.clone(),
        started_at: Utc::now().to_rfc3339(),
    };
}

/// Environment variable through which `launch-parallel-round-1` hands the
/// parent run's `create_issue` opt-in to every workstream (issue #1881).
pub(super) const CREATE_ISSUE_ENV: &str = "AMPLIHACK_CREATE_ISSUE";
const CHECKS_WATCH_INTERVAL_ENV: &str = "AMPLIHACK_CHECKS_WATCH_INTERVAL";

/// Build context map for recipe-based resume.
pub(super) fn build_resume_context(ws: &Workstream) -> HashMap<String, serde_json::Value> {
    build_resume_context_with(ws, |k| std::env::var(k).ok())
}

/// [`build_resume_context`] with the environment lookup injected. The parent's
/// `create_issue` value is forwarded unchanged when set; step-03 decides
/// whether it opts in, so an unset value leaves the workstream on local
/// tracking. The check watch validates its interval when it starts.
pub(super) fn build_resume_context_with(
    ws: &Workstream,
    env: impl Fn(&str) -> Option<String>,
) -> HashMap<String, serde_json::Value> {
    let mut ctx = HashMap::new();
    if let Some(v) = env(CREATE_ISSUE_ENV).filter(|v| !v.trim().is_empty()) {
        ctx.insert("create_issue".to_string(), serde_json::Value::String(v));
    }
    if let Some(v) = env(CHECKS_WATCH_INTERVAL_ENV) {
        ctx.insert(
            "checks_watch_interval".to_string(),
            serde_json::Value::String(v),
        );
    }
    ctx.insert(
        "task_description".to_string(),
        serde_json::Value::String(ws.task.clone()),
    );
    ctx.insert(
        "repo_path".to_string(),
        serde_json::Value::String(".".to_string()),
    );
    ctx.insert("issue_number".to_string(), serde_json::json!(ws.issue));
    ctx.insert(
        "workstream_state_file".to_string(),
        serde_json::Value::String(ws.state_file.to_string_lossy().to_string()),
    );
    ctx.insert(
        "workstream_progress_file".to_string(),
        serde_json::Value::String(ws.progress_file.to_string_lossy().to_string()),
    );
    if !ws.resume_checkpoint.is_empty() {
        ctx.insert(
            "resume_checkpoint".to_string(),
            serde_json::Value::String(ws.resume_checkpoint.clone()),
        );
    }
    // Issue #1966: only a caller-supplied value, byte for byte; no default.
    if let Some(v) = &ws.is_critical_code {
        ctx.insert(
            "is_critical_code".to_string(),
            serde_json::Value::String(v.clone()),
        );
    }

    if !ws.worktree_path.is_empty() {
        ctx.insert(
            "worktree_setup".to_string(),
            serde_json::json!({
                "worktree_path": ws.worktree_path,
                "branch_name": ws.branch,
                "created": false,
            }),
        );
    }
    ctx
}

/// `true` when `recipe` is a recipe name or path that is safe to single-quote
/// into the launcher: non-empty, not option-like, and made only of ASCII
/// letters, digits and `_ . - / + @ :`.
fn is_valid_launcher_recipe(recipe: &str) -> bool {
    !recipe.is_empty()
        && !recipe.starts_with('-')
        && recipe
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.-/+@:".contains(&b))
}

/// Issue #1570: the launcher hands the workstream context to
/// `amplihack recipe run` as a file, so no context value ever becomes an
/// argument and no value is split by the shell.
pub(super) fn recipe_launcher_script(recipe: &str) -> Result<String> {
    if !is_valid_launcher_recipe(recipe) {
        bail!(
            "invalid recipe name '{}': only ASCII letters, digits and `_ . - / + @ :` \
             are allowed, and it must not start with '-'",
            recipe.escape_debug()
        );
    }
    Ok(format!(
        r#"#!/bin/bash
# Workstream launcher - Rust recipe runner execution.
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "$0")" && pwd)"
CONTEXT_JSON="$REPO_ROOT/context.json"
RECIPE={recipe}

echo "Starting recipe: $RECIPE"
echo "Work dir: $REPO_ROOT"

exec amplihack recipe run "$RECIPE" --context-file "$CONTEXT_JSON" --verbose
"#,
        recipe = sh_single_quote(recipe),
    ))
}

/// The profile variables are read through `get`, and the inherited profile
/// name may be replaced by `substitute`; see [`profile_exports`].
pub(super) fn recipe_run_script(
    ws: &Workstream,
    delegate: &str,
    get: impl Fn(&str) -> Option<OsString>,
    substitute: impl Fn(&str) -> Option<String>,
) -> Result<String> {
    let profile_exports = profile_exports(get, substitute)?;
    let (tree_id, depth, max_depth, max_sessions) = session_tree_env(ws);
    Ok(format!(
        r#"#!/bin/bash
cd '{work_dir}'
export AMPLIHACK_TREE_ID='{tree_id}'
export AMPLIHACK_SESSION_DEPTH='{depth}'
export AMPLIHACK_MAX_DEPTH='{max_depth}'
export AMPLIHACK_MAX_SESSIONS='{max_sessions}'
export AMPLIHACK_DELEGATE='{delegate}'
export AMPLIHACK_WORKSTREAM_ISSUE='{issue}'
export AMPLIHACK_WORKSTREAM_PROGRESS_FILE='{progress_file}'
export AMPLIHACK_WORKSTREAM_STATE_FILE='{state_file}'
export AMPLIHACK_WORKTREE_PATH='{worktree_path}'
{profile_exports}exec bash launcher.sh
"#,
        work_dir = ws.work_dir.display(),
        tree_id = tree_id,
        depth = depth + 1,
        max_depth = max_depth,
        max_sessions = max_sessions,
        delegate = delegate,
        issue = ws.issue,
        progress_file = ws.progress_file.display(),
        state_file = ws.state_file.display(),
        worktree_path = ws.worktree_path,
        profile_exports = profile_exports,
    ))
}

pub(super) fn classic_task_markdown(ws: &Workstream) -> String {
    format!(
        "# Issue #{}\n\n{}\n\nUse the canonical {} autonomously via {} and {}. \
         NO QUESTIONS. Work through all required workflow steps. Create PR when complete.",
        ws.issue,
        ws.task,
        workflow::DEFAULT_WORKFLOW_SELECTION,
        workflow::DEV_ORCHESTRATOR_SKILL,
        workflow::SMART_ORCHESTRATOR_RECIPE_COMMAND
    )
}

/// The profile variables are read through `get`, and the inherited profile
/// name may be replaced by `substitute`; see [`profile_exports`].
pub(super) fn classic_run_script(
    ws: &Workstream,
    delegate: &str,
    get: impl Fn(&str) -> Option<OsString>,
    substitute: impl Fn(&str) -> Option<String>,
) -> Result<String> {
    let profile_exports = profile_exports(get, substitute)?;
    let (tree_id, depth, max_depth, max_sessions) = session_tree_env(ws);
    Ok(format!(
        r#"#!/bin/bash
cd '{work_dir}'
export AMPLIHACK_TREE_ID='{tree_id}'
export AMPLIHACK_SESSION_DEPTH='{depth}'
export AMPLIHACK_MAX_DEPTH='{max_depth}'
export AMPLIHACK_MAX_SESSIONS='{max_sessions}'
{profile_exports}{delegate} --subprocess-safe -- {prompt_verb} "{task_reference} Execute task autonomously using the canonical {workflow_selection} via {dev_orchestrator} and {smart_orchestrator}. NO QUESTIONS. Work through all required workflow steps. Create PR when complete."
"#,
        work_dir = ws.work_dir.display(),
        tree_id = tree_id,
        depth = depth + 1,
        max_depth = max_depth,
        max_sessions = max_sessions,
        delegate = delegate,
        prompt_verb = delegate_prompt_verb(delegate),
        task_reference = delegate_task_reference(delegate),
        workflow_selection = workflow::DEFAULT_WORKFLOW_SELECTION,
        dev_orchestrator = workflow::DEV_ORCHESTRATOR_SKILL,
        smart_orchestrator = workflow::SMART_ORCHESTRATOR_RECIPE_COMMAND,
        profile_exports = profile_exports,
    ))
}

/// The production getter for [`profile_exports`]: reads `key` from the
/// process environment at call time.
pub(super) fn env_var_os(key: &str) -> Option<OsString> {
    std::env::var_os(key)
}

/// Issue #1567: `export` lines that pass the pinned Claude login profile to
/// the nested `amplihack` launch. tmux sessions do not inherit the client's
/// environment, so the name (and the root, when one was set) must be written
/// into the script. `CLAUDE_CONFIG_DIR` is not exported: the nested launch
/// rebuilds and verifies the dir from the name. Values are not validated
/// here; the nested launch does that and fails closed.
///
/// A value that is set but not valid UTF-8 is an error, not a skipped line:
/// dropping it would make the nested launch fall back to the default root and
/// possibly to a different account. The error names the variable only.
///
/// Issue #1569: `substitute` may replace the inherited profile name with
/// another profile chosen by auto-switch; it is only asked about a set,
/// non-empty profile name.
pub(super) fn profile_exports(
    get: impl Fn(&str) -> Option<OsString>,
    substitute: impl Fn(&str) -> Option<String>,
) -> Result<String> {
    use crate::commands::profile::{PROFILE_ENV, ROOT_ENV};
    let mut out = String::new();
    for key in [PROFILE_ENV, ROOT_ENV] {
        let Some(raw) = get(key).filter(|v| !v.is_empty()) else {
            continue;
        };
        let Some(value) = raw.to_str() else {
            bail!(
                "{key} is set but is not valid UTF-8; refusing to start the \
                 workstream because the nested launch could not keep the parent's \
                 Claude profile. Unset it or set it to a UTF-8 value"
            );
        };
        let value = match key {
            PROFILE_ENV => substitute(value).unwrap_or_else(|| value.to_string()),
            _ => value.to_string(),
        };
        out.push_str(&format!("export {key}={}\n", sh_single_quote(&value)));
    }
    Ok(out)
}

/// Quotes `value` for POSIX sh: `'...'`, with each `'` written as `'\''`.
pub(super) fn sh_single_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', r"'\''"))
}

fn session_tree_env(ws: &Workstream) -> (String, u32, String, String) {
    let depth: u32 = std::env::var("AMPLIHACK_SESSION_DEPTH")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let tree_id = if ws.workstream_scope.tree_id.is_empty() {
        std::env::var("AMPLIHACK_TREE_ID").unwrap_or_else(|_| format!("{:08x}", rand_u32()))
    } else {
        ws.workstream_scope.tree_id.clone()
    };
    let max_depth = std::env::var("AMPLIHACK_MAX_DEPTH").unwrap_or_else(|_| "3".to_string());
    let max_sessions = std::env::var("AMPLIHACK_MAX_SESSIONS").unwrap_or_else(|_| "10".to_string());
    (tree_id, depth, max_depth, max_sessions)
}
