//! #3129: the goal loop. See each module's header for what it holds.
//!
//! Commit A (shared module): `contract`, `guidance_cli`.
//! Later commits: `goal_tool` (the auto-drive goal), `drive` (nine behaviour
//! tests), `turn_failures` (R1: a failed turn run does not end the run),
//! `required_outcomes` (R2: outcomes checked by name before a merge) and
//! `kept_description` (the evidence goes in a comment when the task keeps the
//! description, and the run merges). `reading_cache` (#3551: readings in
//! one run ask for what does not change without an ETag at most once).
//! `minor_issues` (#3564: one grouped follow-up issue per pull request). They
//! share `support`. Linux only; no sleeps, timers or timeouts.

mod checks_watch_interval;
pub(crate) mod ci_wait;
mod ci_wait_conflict;
mod codex_limit_wait;
mod concluded_checks;
mod contract;
mod drive;
mod due_reset;
pub(crate) mod from_task;
mod gemini_limit_wait;
mod goal_tool;
mod guidance_cli;
mod kept_description;
mod merge_authority;
mod minor_findings;
mod minor_issues;
mod reading_cache;
mod required_outcomes;
pub(crate) mod support;
mod turn_failures;
