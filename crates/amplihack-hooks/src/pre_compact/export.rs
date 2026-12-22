//! Compaction metadata and utility functions.

use crate::state_dir::create_private_dir_all;
use serde_json::Value;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::time::SystemTime;

/// Output for a failed metadata write: only the common
/// `systemMessage` field, which Claude Code accepts for PreCompact and shows to
/// the person. The failure is also logged.
pub(crate) fn error_response(context: &str, error: &anyhow::Error) -> Value {
    let message = format!("{context}: {error}");
    tracing::warn!("{}", message);
    serde_json::json!({ "systemMessage": message })
}

/// The transcript's length now, or `None` (logged) when it cannot be read.
fn transcript_bytes(transcript_path: &Path) -> Option<u64> {
    match fs::metadata(transcript_path) {
        Ok(metadata) => Some(metadata.len()),
        Err(error) => {
            tracing::warn!(
                "Transcript length not recorded for {}: {}",
                transcript_path.display(),
                error
            );
            None
        }
    }
}

/// Append one compaction record to `<session_dir>/logs/compaction_metadata.jsonl`.
pub(crate) fn save_compaction_metadata(
    session_dir: &Path,
    session_id: &str,
    transcript_path: Option<&Path>,
    extra: &Value,
    original_request_preserved: bool,
) -> anyhow::Result<Value> {
    let session_dir = session_dir.join("logs");
    create_private_dir_all(&session_dir)?;

    let mut metadata = serde_json::json!({
        "event": "pre_compact",
        "session_id": session_id,
        "timestamp": now_epoch_secs(),
        "transcript_path": transcript_path.map(|p| p.display().to_string()),
        "transcript_bytes": transcript_path.and_then(transcript_bytes),
        "original_request_preserved": original_request_preserved,
    });
    if let Some(trigger) = extra.get("trigger").and_then(Value::as_str) {
        metadata["compaction_trigger"] = Value::String(trigger.to_string());
    }

    let metadata_file = session_dir.join("compaction_metadata.jsonl");
    let json = serde_json::to_string(&metadata)?;
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(metadata_file)?;
    writeln!(file, "{json}")?;

    Ok(metadata)
}

pub(crate) fn generate_session_id() -> String {
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default();
    format!("session-{}", now.as_secs())
}

fn now_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn error_response_format() {
        let err = anyhow::anyhow!("disk full");
        let resp = error_response("writing log", &err);
        let object = resp.as_object().expect("an object");
        assert!(object.get("hookSpecificOutput").is_none(), "{resp}");
        assert_eq!(object.len(), 1, "{resp}");
        assert!(object["systemMessage"].is_string(), "{resp}");
    }

    #[test]
    fn generate_session_id_format() {
        let id = generate_session_id();
        assert!(id.starts_with("session-"));
        let secs_str = &id["session-".len()..];
        let secs: u64 = secs_str.parse().expect("suffix should be numeric");
        assert!(secs > 1_700_000_000, "timestamp should be recent");
    }

    #[test]
    fn save_compaction_metadata_basic() {
        let tmp = tempfile::tempdir().unwrap();
        let session_dir = tmp.path().join("meta-test");
        let extra = json!({"trigger": "auto"});
        let metadata =
            save_compaction_metadata(&session_dir, "meta-test", None, &extra, true).unwrap();
        assert_eq!(metadata["session_id"], "meta-test");
        assert_eq!(metadata["original_request_preserved"], true);
        assert_eq!(metadata["compaction_trigger"], "auto");
        assert!(metadata["timestamp"].as_u64().unwrap() > 0);
        assert!(
            session_dir
                .join("logs")
                .join("compaction_metadata.jsonl")
                .exists()
        );
    }

    #[test]
    fn save_compaction_metadata_no_trigger() {
        let tmp = tempfile::tempdir().unwrap();
        let session_dir = tmp.path().join("no-trigger");
        let extra = json!({});
        let metadata =
            save_compaction_metadata(&session_dir, "no-trigger", None, &extra, false).unwrap();
        assert_eq!(metadata["original_request_preserved"], false);
        assert!(metadata.get("compaction_trigger").is_none());
    }
}
