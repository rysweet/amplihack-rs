//! Native recipe read commands (`list`, `show`, `validate`).

use crate::command_error::exit_error;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Map as JsonMap, Value as JsonValue, json};
use serde_yaml::{Mapping, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Issue #3931: `recipe await`, pausing a run on an event with no process left.
pub mod await_answer;
/// Issue #1606: `recipe run --detach`.
pub mod detach;
/// Issue #3129: `recipe guidance show|wait`, reading and waiting for guidance.
pub mod guidance;
/// Issue #2535: `recipe guide`, operator guidance for a run's later agent steps.
pub mod guide;
/// Issue #2783: the log-pointer records `recipe guide` finds a run by.
mod guide_records;
pub mod list;
/// Issue #3161: the live runs for a pull request, which `recipe guide` writes
/// to and `recipe guidance show` reads.
mod live_runs;
mod parse;
/// Issue #1606: the processes `recipe stop` signals.
#[cfg(target_os = "linux")]
mod process_tree;
mod resolve;
pub mod run;
/// The run id check, shared by `recipe stop` and `recipe guide`.
pub(crate) mod run_id;
/// Issue #2175: the record `recipe stop <run_id>` finds a run by.
#[cfg(target_os = "linux")]
mod run_record;
pub mod show_validate;
/// Issue #1606: `recipe stop`.
pub mod stop;
pub mod waiting;

pub use list::run_list;
pub(crate) use run::{
    reject_removed_context_keys, warn_if_runner_limit_set, warn_if_step_timeout_set,
};
pub use run::{resolve_context_args, run_recipe, run_recipe_fresh};
pub use show_validate::{run_show, run_validate};

#[cfg(test)]
pub(crate) use parse::parse_recipe_text;
pub(crate) use parse::{parse_recipe_from_input, parse_recipe_from_path, validate_path};
pub(crate) use resolve::{push_unique_path, recipe_search_dirs, resolve_recipe_path};

pub(crate) const MAX_YAML_SIZE_BYTES: usize = 1_000_000;
const RECIPE_FILE_EXTENSIONS: &[&str] = &["yaml", "yml"];

#[derive(Debug, Clone, Copy)]
pub(crate) enum OutputFormat {
    Table,
    Json,
    Yaml,
}

impl OutputFormat {
    pub(crate) fn parse(value: &str) -> Result<Self> {
        match value {
            "table" => Ok(Self::Table),
            "json" => Ok(Self::Json),
            "yaml" => Ok(Self::Yaml),
            other => anyhow::bail!("Invalid format: {other}. Must be table, json, or yaml"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct RecipeDoc {
    pub(crate) name: String,
    #[serde(default)]
    pub(crate) description: String,
    #[serde(default = "default_version")]
    pub(crate) version: String,
    #[serde(default)]
    pub(crate) author: String,
    #[serde(default)]
    pub(crate) tags: Vec<String>,
    #[serde(default)]
    pub(crate) context: BTreeMap<String, Value>,
    #[serde(default)]
    pub(crate) steps: Vec<RawStep>,
    #[serde(default)]
    pub(crate) recursion: Option<Value>,
    #[serde(default)]
    pub(crate) output: Option<Value>,
    #[serde(flatten)]
    pub(crate) extra: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct RawStep {
    pub(crate) id: String,
    #[serde(rename = "type")]
    pub(crate) step_type: Option<String>,
    #[serde(default)]
    pub(crate) command: Option<String>,
    #[serde(default)]
    pub(crate) agent: Option<String>,
    #[serde(default)]
    pub(crate) prompt: Option<String>,
    #[serde(default)]
    pub(crate) output: Option<String>,
    #[serde(default)]
    pub(crate) condition: Option<String>,
    #[serde(default)]
    pub(crate) parse_json: bool,
    #[serde(default)]
    pub(crate) mode: Option<String>,
    #[serde(default)]
    pub(crate) working_dir: Option<String>,
    #[serde(default)]
    pub(crate) timeout: Option<i64>,
    #[serde(default)]
    pub(crate) auto_stage: Option<bool>,
    #[serde(default)]
    pub(crate) recipe: Option<String>,
    #[serde(default, rename = "context")]
    pub(crate) sub_context: Option<BTreeMap<String, Value>>,
    #[serde(flatten)]
    pub(crate) extra: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct RecipeInfo {
    pub(crate) name: String,
    pub(crate) description: String,
    pub(crate) version: String,
    pub(crate) author: String,
    pub(crate) tags: Vec<String>,
    pub(crate) step_count: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct RecipeRunResult {
    pub(crate) recipe_name: String,
    pub(crate) success: bool,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_string",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) run_id: Option<String>,
    /// Issue #3951: the name of the run folder, which `recipe resume`,
    /// `waiting` and `guide` take. `None` for a run without a folder.
    #[serde(
        default,
        deserialize_with = "deserialize_optional_string",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) run_folder_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) log_pointer: Option<RecipeLogPointerSummary>,
    #[serde(default)]
    pub(crate) step_results: Vec<RecipeRunStepResult>,
    #[serde(default)]
    pub(crate) context: JsonMap<String, JsonValue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) phase: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) elapsed_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) heartbeat_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) progress_summary: Option<JsonValue>,
    #[serde(default, flatten)]
    pub(crate) extra: JsonMap<String, JsonValue>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct RecipeLogPointerSummary {
    #[serde(default)]
    pub(crate) run_id: String,
    #[serde(default)]
    pub(crate) recipe_name: String,
    #[serde(default)]
    pub(crate) status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) worktree: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) child_pid: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) exit_code: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) runner_path: Option<String>,
    #[serde(default, skip_serializing_if = "is_json_map_empty")]
    pub(crate) log_paths: JsonMap<String, JsonValue>,
    /// Issue #3427: why a run that is not a success ended so, when the run
    /// records one (an orphan stop, or a build that delivered nothing), or,
    /// whatever the status, that a build's delivery could not be confirmed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) reason: Option<String>,
    /// Issue #3427: `undelivered` when the build report said `delivered`
    /// `false`, `unconfirmed` when it said `null` (a pull request was found
    /// but its state could not be read); absent otherwise. A reader tells
    /// the cases apart from this field and `status`, not from `reason`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) delivery: Option<String>,
}

fn deserialize_optional_string<'de, D>(
    deserializer: D,
) -> std::result::Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(match Option::<JsonValue>::deserialize(deserializer)? {
        Some(JsonValue::String(value)) if !value.is_empty() => Some(value),
        _ => None,
    })
}

fn is_json_map_empty(value: &JsonMap<String, JsonValue>) -> bool {
    value.is_empty()
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct RecipeRunStepResult {
    pub(crate) step_id: String,
    pub(crate) status: String,
    #[serde(default)]
    pub(crate) output: String,
    #[serde(default)]
    pub(crate) error: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) step_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) phase: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) elapsed_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) heartbeat_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) child: Option<JsonValue>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) recent_stdout: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) recent_stderr: Vec<String>,
    #[serde(default, flatten)]
    pub(crate) extra: JsonMap<String, JsonValue>,
}

pub(crate) fn default_version() -> String {
    "1.0.0".to_string()
}

pub(crate) fn home_dir() -> Result<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|value| !value.as_os_str().is_empty())
        .context("HOME is not set")
}

#[cfg(test)]
mod recipe_tests;

#[cfg(all(test, unix))]
mod live_runs_tests;
