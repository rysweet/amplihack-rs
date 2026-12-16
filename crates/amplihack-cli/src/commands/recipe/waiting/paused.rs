//! Issue #3931: the paused entries of `recipe waiting`, one for each run
//! folder that holds a pause record (`await.json`), whether or not a process
//! of that run is alive. A paused run has, by design, no process.

use super::super::live_runs::FoundRun;
use super::{age_seconds, candidate_run_dirs};
use crate::commands::recipe::await_answer::record::{AWAIT_FILE, read_record};
use crate::run_guidance::sanitize::sanitize_line;
use chrono::{DateTime, Utc};
use serde_json::{Value, json};

/// What a paused run waits for, in a few words, for the question column
/// when the record names no question.
pub(super) fn event_summary(kind: &str, params: &Value) -> String {
    let text = |key: &str| params.get(key).and_then(Value::as_str).unwrap_or_default();
    match kind {
        "pr-merge" => format!(
            "pull request {}#{} merged or closed",
            text("repo"),
            match params.get("pr") {
                Some(Value::Number(n)) => n.to_string(),
                Some(Value::String(s)) => s.clone(),
                _ => String::new(),
            }
        ),
        "check" => format!("checks on {} in {} concluded", text("ref"), text("repo")),
        "answer" if !text("path").is_empty() => format!("answer file {}", text("path")),
        "answer" => format!("a new comment on {}", text("comment_on")),
        "question" => "guidance for this run or its pull request".to_string(),
        source => format!("event source {source}"),
    }
}

/// One entry for each run folder holding a usable pause record.
pub(super) fn paused_items(found: &[FoundRun], now: DateTime<Utc>) -> Vec<Value> {
    let mut items = Vec::new();
    for dir in candidate_run_dirs(found) {
        let path = dir.join(AWAIT_FILE);
        if std::fs::symlink_metadata(&path).is_err() {
            continue;
        }
        let record = match read_record(&path) {
            Ok(record) => record,
            Err(error) => {
                eprintln!(
                    "recipe waiting: warning: skipped {}",
                    sanitize_line(&error.to_string())
                );
                continue;
            }
        };
        let question = match record.question.as_str() {
            "" => event_summary(&record.event.kind, &record.event.params),
            q => q.to_string(),
        };
        items.push(json!({
            "kind": "paused",
            "class": record.event.kind,
            "run_id": record.run_id,
            "run_dir": dir.display().to_string(),
            "recipe": record.recipe,
            "step": record.step,
            "target": record.target,
            "owner": record.owner,
            "question": question,
            "started_at": record.paused_at,
            "age_seconds": age_seconds(&record.paused_at, now),
        }));
    }
    items
}
