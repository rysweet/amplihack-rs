//! Issue #3931: a drive whose step failed while its pull request is open.
//!
//! The recipe runner stops a recipe at the first failed step, so no later
//! step of the drive can pause the run. `recipe run` does it here instead,
//! once its last attempt has ended. It applies only when the goal loop left
//! no end of its own (that end is routed by `autodrive_goal_pause.sh`), the
//! run names a pull request, and GitHub does not say the pull request is
//! merged or closed. The pause is a `question` for the operator. The saved
//! run starts again at the failed step.

use std::collections::BTreeMap;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use anyhow::Result;
use serde_json::{Map, Value, json};

use super::event::{CheckCtx, Outcome, check_once};
use super::{PAUSED_EXIT, pause};
use crate::cli_subcommands::AwaitArgs;
use crate::commands::recipe::live_runs::{goal_pr, read_json_capped, state_goal_pr};
use crate::run_guidance::env::pr_ref_from_context;
use crate::run_guidance::fs_safety::{DirState, dir_state};
use crate::run_guidance::pr_key::PrRef;
use crate::run_guidance::sanitize::sanitize_line;

/// Who answers when a step failed and no turn named an owner.
const OWNER: &str = "the operator who started this run";
/// The most characters of a failure put in the question.
const MAX_FAILURE_CHARS: usize = 300;
/// The largest `pr.json` read.
const MAX_PR_JSON: u64 = 64 * 1024;

/// What `recipe run` knows about the drive that failed.
pub(crate) struct FailedDrive<'a> {
    pub run_dir: &'a Path,
    /// The operator inputs of the run.
    pub inputs: &'a BTreeMap<String, String>,
    /// The runner's final context, or empty when it left none.
    pub context: &'a Map<String, Value>,
    pub working_dir: &'a Path,
    pub state_dir: Option<&'a Path>,
    /// The failed step, or empty.
    pub step: &'a str,
    pub failure: &'a str,
}

/// Writes the pause record. `true` when the run paused, `false` when there is
/// no open pull request to leave behind.
pub(crate) fn pause_failed_drive(drive: &FailedDrive<'_>) -> Result<bool> {
    let Some(pr) = known_pr(drive) else {
        return Ok(false);
    };
    if ended_on_github(&pr, drive.run_dir) {
        return Ok(false);
    }
    let target = url_of(&pr);
    let failure: String = sanitize_line(drive.failure)
        .chars()
        .take(MAX_FAILURE_CHARS)
        .collect();
    let question = format!(
        "{} failed while {target} was open: {failure}. How should the run go on?",
        match drive.step {
            "" => "The run".to_string(),
            step => format!("Step {step}"),
        }
    );
    let (code, _) = pause(&AwaitArgs {
        kind: "question".to_string(),
        // The pull request merged or closed by hand also answers it, as for
        // the goal loop's pauses.
        params: Some(json!({"pr_end": target}).to_string()),
        run_dir: Some(drive.run_dir.display().to_string()),
        step: Some(drive.step.to_string()),
        target: Some(target),
        owner: Some(OWNER.to_string()),
        question: Some(question),
        autodrive_state_dir: drive.state_dir.map(|d| d.display().to_string()),
        ..AwaitArgs::default()
    })?;
    Ok(code == PAUSED_EXIT)
}

pub(super) fn url_of(pr: &PrRef) -> String {
    format!(
        "https://github.com/{}/{}/pull/{}",
        pr.owner, pr.repo, pr.number
    )
}

/// The run's pull request: the one the operator named, else the one a build
/// in this run folder recorded, the one a finished step returned, or the one
/// the goal loop's reading names.
fn known_pr(drive: &FailedDrive<'_>) -> Option<PrRef> {
    pr_ref_from_context(drive.inputs, drive.working_dir)
        .or_else(|| built_pr(drive.run_dir))
        .or_else(|| {
            ["build_result", "light_pr_url", "build_preflight"]
                .iter()
                .find_map(|key| pr_in_output(drive.context.get(*key)?))
        })
        .or_else(|| goal_pr(drive.run_dir))
}

pub(crate) fn pr_of_url(url: &str) -> Option<PrRef> {
    let context = BTreeMap::from([("pr_url".to_string(), url.trim().to_string())]);
    pr_ref_from_context(&context, Path::new("/"))
}

/// A pull request URL in a step's output: the text itself, or the `pr_url`
/// of a JSON object, given as an object or as its text.
fn pr_in_output(output: &Value) -> Option<PrRef> {
    match output {
        Value::String(text) => match serde_json::from_str::<Value>(text) {
            Ok(parsed @ (Value::Object(_) | Value::String(_))) if parsed != *output => {
                pr_in_output(&parsed)
            }
            _ => pr_of_url(text),
        },
        Value::Object(map) => pr_of_url(map.get("pr_url")?.as_str()?),
        _ => None,
    }
}

/// The pull request the saved inputs of a run name.
pub(super) fn saved_pr(saved: &Map<String, Value>, working_dir: &Path) -> Option<PrRef> {
    let inputs = saved
        .iter()
        .map(|(key, value)| (key.clone(), super::resume_inputs::as_text(value)))
        .collect();
    pr_ref_from_context(&inputs, working_dir)
}

/// The pull request a run records: the build loop's, else the goal loop's
/// reading in the run folder or in the state folder the run's inputs name
/// (`state_dir`, absolute). A resume of a dead run takes it from here.
pub(crate) fn run_pr(run_dir: &Path, state_dir: Option<&Path>) -> Option<PrRef> {
    built_pr(run_dir)
        .or_else(|| goal_pr(run_dir))
        .or_else(|| state_goal_pr(state_dir.filter(|d| d.is_absolute())?))
}

/// The newest `<run_dir>/build-goal/build.*/pr.json`, which the build loop
/// writes when it opens or adopts its pull request.
fn built_pr(run_dir: &Path) -> Option<PrRef> {
    let root = run_dir.join("build-goal");
    if !matches!(dir_state(&root), Ok(DirState::Trusted)) {
        return None;
    }
    let mut records: Vec<((i64, i64), PathBuf)> = std::fs::read_dir(&root)
        .ok()?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|dir| matches!(dir_state(dir), Ok(DirState::Trusted)))
        .filter_map(|dir| {
            let path = dir.join("pr.json");
            let meta = std::fs::symlink_metadata(&path).ok()?;
            Some(((meta.mtime(), meta.mtime_nsec()), path))
        })
        .collect();
    records.sort();
    records
        .iter()
        .rev()
        .find_map(|(_, path)| pr_of_url(read_json_capped(path, MAX_PR_JSON)?.get("url")?.as_str()?))
}

/// Whether GitHub says the pull request is merged or closed. An unreadable
/// state is not an end, so the run pauses and the pull request is not lost.
fn ended_on_github(pr: &PrRef, run_dir: &Path) -> bool {
    let params = json!({"repo": format!("{}/{}", pr.owner, pr.repo), "pr": pr.number});
    let ctx = CheckCtx {
        run_dir,
        guidance_mark: "",
        pausing: false,
    };
    matches!(
        check_once("pr-merge", &params, &ctx),
        Ok(Outcome::Occurred(_))
    )
}

#[cfg(test)]
#[path = "failed_drive_tests.rs"]
mod tests;
