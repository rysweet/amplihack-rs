//! Issue #3931: `amplihack recipe close-run <run_id> --outcome O`.
//!
//! The drive's merge-cleanup step calls it from inside the run, once the
//! goal loop ends `merged` or `closed`, and its merge-ready hand-off calls it
//! with `handoff`. An operator can call it for a paused run too. The work is
//! `cleanup::sweep::close_run`; this file finds and checks the run folder and
//! decides who writes `run.json`: the run's own `recipe run` when it is the
//! caller (it adopts the recorded outcome when it ends), this command when no
//! attempt of the run is alive. Another live attempt is refused.

use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde_json::json;

use super::RUN_DIR_ENV;
use super::resume::attempt_alive;
use crate::command_error::exit_error;
use crate::commands::cleanup::sweep::close_run::{CLOSE_OUTCOMES, CloseRequest, close_run};
use crate::commands::recipe::run_id::validate_run_id;
use crate::run_guidance::pr_key::parse_pr_url;
use crate::run_guidance::sanitize::sanitize_line;

/// `amplihack recipe close-run`.
pub fn run_close_run(
    run_id: &str,
    outcome: &str,
    pr: Option<&str>,
    repo: Option<&str>,
    json_out: bool,
) -> Result<()> {
    match close(run_id, outcome, pr, repo, json_out) {
        Ok(()) => Ok(()),
        Err(error) => {
            eprintln!("{}", sanitize_line(&format!("recipe close-run: {error:#}")));
            Err(exit_error(1))
        }
    }
}

/// The run's pull request as `owner/repo` and number, from a URL or a
/// number with `--repo`.
pub(crate) fn pr_of(pr: Option<&str>, repo: Option<&str>) -> Result<Option<(String, u64)>> {
    let Some(pr) = pr.filter(|p| !p.is_empty()) else {
        if repo.is_some_and(|r| !r.is_empty()) {
            bail!("--repo needs --pr");
        }
        return Ok(None);
    };
    if pr.starts_with("https://") {
        let r = parse_pr_url(pr).map_err(|e| anyhow::anyhow!("--pr: {e}"))?;
        return Ok(Some((format!("{}/{}", r.owner, r.repo), r.number)));
    }
    let params = json!({"repo": repo.unwrap_or_default(), "pr": pr});
    super::event::repo_and_number(&params).map(Some)
}

/// Whether `run_dir` is the folder of the run this process is a step of.
fn is_own_run(run_dir: &Path) -> bool {
    let Some(own) = std::env::var_os(RUN_DIR_ENV).filter(|v| !v.is_empty()) else {
        return false;
    };
    match (std::fs::canonicalize(own), std::fs::canonicalize(run_dir)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// The run folder of `run_id` under the work root, checked: a real folder
/// of this user that no one else can write.
fn run_dir_of(run_id: &str) -> Result<PathBuf> {
    if !validate_run_id(run_id) {
        bail!("invalid recipe run id");
    }
    let root = crate::commands::cleanup::work_root::resolve_from_env()?;
    let run_dir = root.runs_dir().join(run_id);
    super::record::check_run_dir(&run_dir)?;
    let meta = std::fs::symlink_metadata(&run_dir)?;
    if meta.mode() & 0o022 != 0 {
        bail!(
            "refusing run folder {}: writable by others",
            run_dir.display()
        );
    }
    Ok(run_dir)
}

fn close(
    run_id: &str,
    outcome: &str,
    pr: Option<&str>,
    repo: Option<&str>,
    json_out: bool,
) -> Result<()> {
    if !CLOSE_OUTCOMES.contains(&outcome) {
        bail!("--outcome must be one of {}", CLOSE_OUTCOMES.join(", "));
    }
    let pr = pr_of(pr, repo)?;
    let run_dir = run_dir_of(run_id)?;
    let own = is_own_run(&run_dir);
    if !own && attempt_alive(&run_dir) {
        bail!("run {run_id} has a live attempt; close it from its own step or stop it first");
    }
    let entry = close_run(&CloseRequest {
        run_dir: &run_dir,
        run_id,
        outcome,
        pr,
        write_run_json: !own,
    })
    .context("cannot close the run")?;
    if json_out {
        println!(
            "{}",
            json!({"run_id": run_id, "outcome": outcome, "entry": entry})
        );
    } else {
        let count = |key: &str| {
            entry
                .get(key)
                .and_then(|v| v.as_array())
                .map_or(0, Vec::len)
        };
        println!(
            "{}",
            sanitize_line(&format!(
                "run {run_id} closed as {outcome}: {} removed, {} kept (cleanup-record.json)",
                count("removed"),
                count("skipped")
            ))
        );
    }
    Ok(())
}
