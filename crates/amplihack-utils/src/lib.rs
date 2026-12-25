//! # amplihack-utils
//!
//! Foundational utilities for the amplihack ecosystem.
//!
//! ## Modules
//!
//! - [`slugify`](mod@slugify) — URL-safe slug generation with Unicode normalization
//! - [`defensive`] — LLM response parsing, file I/O retry, prompt isolation
//! - [`process`] — Cross-platform process management with timeout support
//! - [`project_init`] — Project initialization and `PROJECT.md` management
//! - [`claude_md`] — `CLAUDE.md` preservation and version management
//! - [`cleanup`] — Cleanup registry and handler for tracked temporary paths
//! - [`prerequisites`] — Tool detection and installation guidance
//! - [`worktree`] — Git worktree detection and shared runtime directory resolution
//! - [`settings_generator`] — Plugin settings generation, merging, and writing
//! - [`power_steering`] — Power-steering re-enable prompt with timeout
//! - [`plugin_manifest`] — Plugin manifest types and validation
//! - [`plugin_manager`] — Plugin installation, uninstallation, and path resolution
//! - [`plugin_cli`] — CLI command handlers for plugin management
//! - [`simple_tui`] — Simple TUI testing framework with gadugi and subprocess fallback
//! - [`knowledge_builder`] — Knowledge Builder orchestrator (Socratic method pipeline)
//! - [`llm_client`] — SDK launcher detection and LLM completion routing
//! - [`bundle_generator`] — Agent bundle generation, packaging, and distribution
//! - [`docker_manager`] — Docker container management for isolated execution
//! - [`codex_capacity`] — Live Codex rate-limit readings (issue #2001)
//! - [`idle_watchdog`] — Idle/liveness watchdog supervising child processes (issue #867)

/// Single source of truth for resolving the active agent binary identifier.
pub mod agent_binary;
/// The SessionEnd marker contract shared by the hook and `amplihack agent`.
pub mod agent_marker;
pub mod artifact_guard;
/// Exponential-with-jitter retry backoff bounded by a wall-clock budget.
/// Shared by the Azure remote pipeline and the recipe runner's transient
/// transport retry (issues #1267).
pub mod backoff;
pub mod binary_finder;
pub mod bundle_generator;
pub mod bundle_selection;
pub mod claude_capacity;
pub mod claude_md;
/// What counts as a Claude Code process, shared by `amplihack agent` and
/// the resume hooks (issue #3791).
pub mod claude_names;
/// Platform-package selection and native-binary materialization checks for
/// `@anthropic-ai/claude-code`. See issue #1266.
pub mod claude_native;
pub mod cleanup;
/// Injectable clock for timed waits (issue #2019).
pub mod clock;
/// Live Codex rate-limit readings through `codex app-server` (issue #2001).
pub mod codex_capacity;
/// Local Codex executable, npm layout, and required-helper validation.
pub mod codex_installation;
pub mod defensive;
pub mod docker_detector;
pub mod docker_manager;
pub mod file_event;
pub mod hook_merge;
/// Idle/liveness watchdog for supervising long-running child processes.
/// See issue #867.
pub mod idle_watchdog;
pub mod kb_types;
pub mod knowledge_builder;
/// THE single repo-wide answer to "which binary do we launch, is it healthy,
/// and do we need to install anything?". See `docs/LAUNCH_TARGET_RESOLUTION.md`
/// and issue #1266.
pub mod launch_target;
pub mod launcher_context;
/// The models whose own limit Claude Code names (issues #3537, #3706).
pub mod limit_model;
/// Shared defaults and selection policy for model-visible skills and agents.
pub mod list_selection;
#[deprecated(
    since = "0.18.0",
    note = "use trace_logger directly; this compatibility module will be removed in 0.19.0"
)]
pub mod litellm_callbacks;
pub mod litellm_proxy;
pub mod llm_client;
pub mod observability;
pub mod organisation_affinity;
/// Stdin writer and UTF-8-safe truncation for large child payloads (issue #1570).
pub mod payload_delivery;
pub mod plugin_cli;
pub mod plugin_manager;
pub(crate) mod plugin_manager_paths;
pub mod plugin_manifest;
pub mod plugin_verifier;
pub mod power_steering;
pub mod prerequisites;
pub mod process;
pub mod project_init;
pub(crate) mod project_init_detect;
/// Subprocess prompt-delivery helper (argv/tempfile/stdin/file-reference).
/// See Simard issue #1897 and amplihack-rs issue #1570.
pub mod prompt_delivery;
pub mod resolve_bundle_asset;
/// `IS_SANDBOX=1` for `claude --dangerously-skip-permissions` as root (issue #1482).
pub mod root_sandbox;
pub mod rotator_status;
pub mod runtime_assets;
/// The per-user runtime root (issues #1995, #2160).
pub mod runtime_root;
/// Secure file and directory creation with restrictive permissions.
pub mod secure_files;
pub mod send_input_allowlist;
pub mod settings_generator;
pub(crate) mod settings_helpers;
pub mod simple_tui;
pub(crate) mod simple_tui_runner;
pub mod slugify;
pub mod terminal_launcher;
pub mod trace_logger;
pub mod user_config;
pub mod uvx_manager;
pub mod worktree;

// Re-export the most commonly used items at crate root.
pub use defensive::{
    ParseLlmJsonError, parse_llm_json, parse_llm_json_result, validate_json_schema,
};
pub use process::{CommandResult, ProcessManager};
pub use slugify::slugify;

/// Crate-wide serial lock for tests that mutate process-global state
/// (environment variables, current directory). Tests across different
/// modules share process-global state, so a per-module lock is insufficient
/// to prevent races under `cargo test --jobs N`. All such tests must acquire
/// this single shared lock.
#[cfg(test)]
pub(crate) mod test_serial {
    use std::sync::MutexGuard;

    /// Acquire the crate-wide test serialization guard. Poisoned locks are
    /// recovered so a panicking test does not cascade into false failures.
    pub(crate) fn acquire() -> MutexGuard<'static, ()> {
        crate::test_support::env_lock()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

#[cfg(test)]
mod test_support;
