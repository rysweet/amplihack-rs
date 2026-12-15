//! Issue #3364: the open-decisions entries of `recipe waiting`.

use super::super::live_runs::FoundRun;
use super::{OPEN_DECISIONS_FILE, age_seconds, candidate_run_dirs, field, read_record, run_id_of};
use crate::run_guidance::fs_safety::{DirState, dir_state};
use crate::run_guidance::pr_key::{parse_pr_url, pr_guidance_dir, pr_key, state_root};
use crate::run_guidance::sanitize::sanitize_line;
use crate::run_guidance::{GUIDANCE_DIR, is_entry_name};
use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;

/// The state of each pull request, read once per listing with `gh pr view`.
#[derive(Default)]
pub(super) struct GhPrState(HashMap<String, Option<String>>);

impl GhPrState {
    /// `OPEN`, `MERGED` or `CLOSED`, or `None` when `gh` could not say.
    fn of(&mut self, url: &str) -> Option<String> {
        if let Some(known) = self.0.get(url) {
            return known.clone();
        }
        let state = std::process::Command::new("gh")
            .args(["pr", "view", url, "--json", "state"])
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            .ok()
            .filter(|out| out.status.success())
            .and_then(|out| serde_json::from_slice::<Value>(&out.stdout).ok())
            .and_then(|v| v.get("state")?.as_str().map(str::to_uppercase));
        if state.is_none() {
            eprintln!(
                "recipe waiting: warning: could not read the state of {} with gh; it stays listed",
                sanitize_line(url)
            );
        }
        self.0.insert(url.to_string(), state.clone());
        state
    }
}

/// Whether a guidance entry newer than `created` is in `dirs`. Entry names
/// begin with their UTC time, `YYYYMMDDTHHMMSS.nnnnnnnnnZ`, so they compare
/// as text with `created` in the same form.
pub(super) fn answered_after(created: DateTime<Utc>, dirs: &[PathBuf]) -> bool {
    let key = created.format("%Y%m%dT%H%M%S%.9fZ").to_string();
    dirs.iter()
        .filter(|d| matches!(dir_state(d), Ok(DirState::Trusted)))
        .filter_map(|d| std::fs::read_dir(d).ok())
        .flat_map(|listing| listing.flatten())
        .filter_map(|e| e.file_name().into_string().ok())
        .any(|name| is_entry_name(&name) && name[..key.len()] > *key)
}

/// One entry for each run whose open-decisions record is not yet answered
/// and whose pull request is not merged or closed.
pub(super) fn open_decision_items(
    found: &[FoundRun],
    now: DateTime<Utc>,
    gh: &mut GhPrState,
) -> Vec<Value> {
    let mut items = Vec::new();
    for dir in candidate_run_dirs(found) {
        let Some(record) = read_record(&dir, OPEN_DECISIONS_FILE) else {
            continue;
        };
        let target = field(&record, "target");
        let created = field(&record, "created_at");
        let pr = parse_pr_url(target).ok();
        let mut guidance = vec![dir.join(GUIDANCE_DIR)];
        if let (Some(pr), Ok(root)) = (&pr, state_root()) {
            guidance.push(pr_guidance_dir(
                &root,
                &pr_key(&pr.owner, &pr.repo, pr.number),
            ));
        }
        if let Ok(at) = DateTime::parse_from_rfc3339(created)
            && answered_after(at.with_timezone(&Utc), &guidance)
        {
            continue;
        }
        let pr_state = pr
            .as_ref()
            .map(|_| gh.of(target).unwrap_or_else(|| "unknown".to_string()));
        if matches!(pr_state.as_deref(), Some("MERGED" | "CLOSED")) {
            continue;
        }
        let strings = |key: &str| -> Vec<String> {
            record
                .get(key)
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default()
        };
        items.push(json!({
            "kind": "open-decisions",
            "run_id": run_id_of(&record, &dir),
            "run_dir": dir.display().to_string(),
            "target": target,
            "questions": strings("questions"),
            "where": strings("where"),
            "created_at": created,
            "age_seconds": age_seconds(created, now),
            "pr_state": pr_state,
        }));
    }
    items
}
