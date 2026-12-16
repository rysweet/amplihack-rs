//! Issue #3931: the `key=value` context a resumed run is started with.
//!
//! The saved inputs are handed back except the keys the runner writes for
//! itself, which are dropped by name, and keys that carry secrets or
//! authority. Merge authority only narrows: a stored truthy `no_merge` is
//! kept for every recipe, a value that would turn merging on is dropped,
//! and a resumed drive is always started with `no_merge=true`.
//!
//! A drive started from a task names no pull request in its inputs. Its
//! first steps open one, and repeating them would open a second. So when the
//! saved inputs name none, the paused run's pull request is added as
//! `pr_number` and `pr_url`, and the resumed drive goes on with it.

use serde_json::{Map, Value};

use crate::run_guidance::pr_key::PrRef;

/// `autodrive_` keys the runner or a drive step writes into the context for
/// itself. Every other `autodrive_` key is an operator setting and is kept.
const RUNNER_KEYS: &[&str] = &[
    "autodrive_authorization",
    "autodrive_invocation_file",
    "autodrive_task_input",
    "autodrive_outcome",
    "autodrive_summary",
    "autodrive_finalization",
    "autodrive_goal_pr",
    "autodrive_pr_input",
    "autodrive_unmerged_check",
];

/// Keys set below from the record or the narrowing rules, never copied.
const SET_HERE: &[&str] = &["await_result", "no_merge", "autodrive_dry_run"];

/// Whether a saved key is handed back as it is.
fn kept_key(key: &str) -> bool {
    !(RUNNER_KEYS.contains(&key)
        || SET_HERE.contains(&key)
        || key.to_ascii_uppercase().starts_with("AMPLIHACK_")
        || super::super::run::removed_keys::REMOVED_CONTEXT_KEYS
            .iter()
            .any(|(removed, _)| *removed == key)
        || super::record::is_secret_key(key)
        || key.is_empty()
        || key.contains('='))
}

pub(crate) fn as_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// Whether a `no_merge` value keeps merging off. Anything that is not
/// plainly "off" counts, so an unclear value never turns merging on.
fn keeps_merging_off(value: &str) -> bool {
    !matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "" | "false" | "0" | "no" | "off"
    )
}

fn named(saved: &Map<String, Value>, key: &str) -> bool {
    saved
        .get(key)
        .is_some_and(|v| !as_text(v).trim().is_empty())
}

/// What a resumed run is started with.
pub(crate) struct ResumeInputs<'a> {
    pub saved: &'a Map<String, Value>,
    /// The state folder the record names, or empty.
    pub autodrive_state_dir: &'a str,
    /// The value given to the run as `await_result`.
    pub result: &'a Value,
    pub drive: bool,
    /// The pull request the paused run was working on, when known.
    pub pr: Option<&'a PrRef>,
}

/// The `key=value` context of the resumed run.
pub(crate) fn resume_context(inputs: &ResumeInputs<'_>) -> Vec<String> {
    let saved = inputs.saved;
    let mut args: Vec<String> = saved
        .iter()
        .filter(|(key, _)| kept_key(key))
        .filter(|(key, _)| !(inputs.drive && key.as_str() == "autodrive_state_dir"))
        .map(|(key, value)| format!("{key}={}", as_text(value)))
        .collect();
    let stored_no_merge = saved.get("no_merge").map(as_text);
    if inputs.drive {
        // A dry run stays a dry run, and no resumed drive ever carries
        // merge authority.
        if saved.get("autodrive_dry_run").map(as_text).as_deref() == Some("true") {
            args.push("autodrive_dry_run=true".to_string());
        }
        args.push("no_merge=true".to_string());
        let state_dir = match inputs.autodrive_state_dir {
            "" => saved
                .get("autodrive_state_dir")
                .map(as_text)
                .unwrap_or_default(),
            dir => dir.to_string(),
        };
        if !state_dir.is_empty() {
            args.push(format!("autodrive_state_dir={state_dir}"));
        }
        if let Some(pr) = inputs.pr
            && !named(saved, "pr_number")
            && !named(saved, "pr_url")
        {
            args.push(format!("pr_number={}", pr.number));
            args.push(format!(
                "pr_url=https://github.com/{}/{}/pull/{}",
                pr.owner, pr.repo, pr.number
            ));
        }
    } else if let Some(value) = stored_no_merge.filter(|v| keeps_merging_off(v)) {
        args.push(format!("no_merge={value}"));
    }
    args.push(format!("await_result={}", inputs.result));
    args
}

#[cfg(test)]
#[path = "resume_inputs_tests.rs"]
mod tests;
