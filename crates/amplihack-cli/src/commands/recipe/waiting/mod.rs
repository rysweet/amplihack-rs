//! Issue #3364: `amplihack recipe waiting [--json]`, the runs on this host
//! that wait for an owner, a service event or guidance, and the runs that
//! ended with open decisions.
//!
//! Two records, both written into a run's own folder (`AMPLIHACK_RUN_DIR`):
//!
//! - `waiting.json` has `run_id`, `target`, `turn` and `started_at`. The turn
//!   tool writes an owner wait with `owner` and `question` before it starts
//!   `recipe guidance wait`. A record with no `class` lists as `owner`. The
//!   goal loop writes service waits with `class` `service_connection` or
//!   `usage_limit`, `service` (the harness), and, for a usage limit, `account`
//!   (the label of the harness's home folder). These have no `owner` or
//!   `question`. A reading whose GitHub read was declined with no retry
//!   deadline writes `class` `github-rate-limit` and `resource` (the declined
//!   GitHub resource), with an empty `owner` and a `question`, before waiting
//!   for guidance. Each writer removes its record when the wait returns.
//!   JSON entries include `class`, `service`, `account` and `resource`; the
//!   last three are null when absent. Text output has six columns: kind,
//!   class, age, owner, question and run id. A GitHub wait shows GitHub and
//!   the resource in the owner column, and guidance or the owner's stop in
//!   the question column. Waiting records are listed only for live runs,
//!   found from the session pointers as
//!   `recipe guide <PR URL>` finds live runs ([`scan_runs`]), so a record left
//!   behind by a run that has ended is never listed.
//! - `open-decisions.json`, written by the review workflow's agent step when
//!   disagreements or design questions stay open. It has `run_id`,
//!   `target` (the pull request), `questions`, `where` and `created_at`. It
//!   is read from the run folders in the session pointers and from the run
//!   folders directly under the work root's `runs/` folder (a nested run has
//!   no pointer of its own). It is listed until a guidance entry newer than
//!   `created_at` is in the run's guidance folder or the pull request's, or
//!   until `gh pr view` reports the pull request merged or closed.
//!
//! - `await.json`, the pause record of issue #3931, written by `recipe
//!   await` when a run pauses on an event and leaves no process. It is
//!   listed whether or not the run is live, with kind `paused` and class
//!   the event kind (`question`, `answer`, `pr-merge`, `check` or a
//!   configured source), from the same run folders as open decisions. A
//!   record that fails the checks of `await_answer::record` is skipped with
//!   a warning.
//!
//! Nothing here writes, waits or retries. A record that exists but cannot be
//! read is skipped with a warning on stderr that includes its path. Exit 0
//! whenever the listing ran.

use super::guide::{RootChecks, accept_recorded};
use super::live_runs::{FoundRun, read_json_capped, scan_runs};
use crate::commands::cleanup::work_root;
use crate::run_guidance::fs_safety::{DirState, dir_state};
use crate::run_guidance::sanitize::sanitize_line;
use anyhow::Result;
use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

mod open_decisions;
mod paused;
mod text;

use open_decisions::{GhPrState, open_decision_items};
use text::text_line;

/// The record of a run's owner, service, usage-limit or GitHub reading wait.
pub(crate) const WAITING_FILE: &str = "waiting.json";
/// The record a run that ended with open decisions keeps in its folder.
pub(crate) const OPEN_DECISIONS_FILE: &str = "open-decisions.json";
/// The largest record read.
const MAX_RECORD_BYTES: u64 = 256 * 1024;

/// `amplihack recipe waiting`.
pub fn run_waiting(json_out: bool) -> Result<()> {
    let now = Utc::now();
    let found = scan_runs("recipe waiting", |record, recorded, roots| {
        Some(accept_recorded(recorded, record.run_id.as_deref(), roots).map(|(dir, _)| dir))
    });
    let mut items = waiting_items(&found, now);
    items.extend(paused::paused_items(&found, now));
    items.extend(open_decision_items(&found, now, &mut GhPrState::default()));
    if json_out {
        println!("{}", serde_json::to_string(&items)?);
    } else {
        for item in &items {
            println!("{}", text_line(item));
        }
    }
    Ok(())
}

/// A string field of `record`, or `""`.
pub(super) fn field<'a>(record: &'a Value, key: &str) -> &'a str {
    record.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// The run id a record names, or the run folder's name when it names none.
pub(super) fn run_id_of(record: &Value, run_dir: &Path) -> String {
    match field(record, "run_id") {
        "" => run_dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        id => id.to_string(),
    }
}

/// Seconds from `at` (RFC 3339) to `now`, or `None` when `at` does not parse.
pub(super) fn age_seconds(at: &str, now: DateTime<Utc>) -> Option<i64> {
    let at = DateTime::parse_from_rfc3339(at).ok()?;
    Some((now - at.with_timezone(&Utc)).num_seconds().max(0))
}

/// The record named `file` in `run_dir`. `None`, silently, when there is
/// none; `None`, with a warning naming the path, when it cannot be read.
pub(super) fn read_record(run_dir: &Path, file: &str) -> Option<Value> {
    let path = run_dir.join(file);
    if std::fs::symlink_metadata(&path).is_err() {
        return None;
    }
    let record = read_json_capped(&path, MAX_RECORD_BYTES).filter(Value::is_object);
    if record.is_none() {
        eprintln!(
            "recipe waiting: warning: skipped {}: not a readable JSON object of this user",
            sanitize_line(&path.display().to_string())
        );
    }
    record
}

/// One entry for each live run that holds a waiting record.
fn waiting_items(found: &[FoundRun], now: DateTime<Utc>) -> Vec<Value> {
    found
        .iter()
        .filter(|run| run.live)
        .filter_map(|run| run.accepted.as_ref().ok())
        .filter_map(|dir| {
            let record = read_record(dir, WAITING_FILE)?;
            let started = field(&record, "started_at");
            let class = match field(&record, "class") {
                "" => "owner",
                c => c,
            };
            let optional = |key: &str| record.get(key).and_then(Value::as_str);
            Some(json!({
                "kind": "waiting",
                "class": class,
                "service": optional("service"),
                "account": optional("account"),
                "resource": optional("resource"),
                "run_id": run_id_of(&record, dir),
                "run_dir": dir.display().to_string(),
                "target": field(&record, "target"),
                "owner": field(&record, "owner"),
                "question": field(&record, "question"),
                "turn": field(&record, "turn"),
                "started_at": started,
                "age_seconds": age_seconds(started, now),
            }))
        })
        .collect()
}

/// Every run folder that may hold an open-decisions record: those the
/// session pointers name, then those directly under the work root's `runs/`
/// folder, each once and only when it passes the folder checks.
pub(super) fn candidate_run_dirs(found: &[FoundRun]) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = found
        .iter()
        .filter_map(|run| run.accepted.clone().ok())
        .collect();
    if let Ok(root) = work_root::resolve_from_env() {
        let runs = root.runs_dir();
        if matches!(dir_state(&runs), Ok(DirState::Trusted))
            && let Ok(listing) = std::fs::read_dir(&runs)
        {
            let mut roots = RootChecks::default();
            for entry in listing.flatten() {
                let path = entry.path();
                if let Some(text) = path.to_str()
                    && let Ok((dir, _)) = accept_recorded(text, None, &mut roots)
                {
                    dirs.push(dir);
                }
            }
        }
    }
    let mut seen = HashSet::new();
    dirs.retain(|d| seen.insert(d.canonicalize().unwrap_or_else(|_| d.clone())));
    dirs
}

#[cfg(test)]
mod tests;
