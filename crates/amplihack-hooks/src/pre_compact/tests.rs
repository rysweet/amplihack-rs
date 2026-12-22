//! Tests for pre-compact hook.

use super::export::generate_session_id;
use super::*;
use crate::protocol::Hook;
use crate::test_support::env_lock;
use amplihack_types::HookInput;
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};

/// The last record in `<logs>/compaction_metadata.jsonl`.
fn last_metadata(logs: &Path) -> Value {
    let text = fs::read_to_string(logs.join("compaction_metadata.jsonl")).unwrap();
    let line = text.lines().last().expect("one metadata record");
    serde_json::from_str(line).unwrap()
}

#[test]
fn handles_unknown_events() {
    let hook = PreCompactHook;
    let result = hook.process(HookInput::Unknown).unwrap();
    assert!(result.as_object().unwrap().is_empty());
}

#[test]
fn generates_session_id() {
    let id = generate_session_id();
    assert!(id.starts_with("session-"));
}

const REQUEST: &str = "Implement the invented widget report and verify every row.";

/// Bytes the calling thread has read and written so far (Linux only).
#[cfg(target_os = "linux")]
fn thread_io_bytes() -> u64 {
    fs::read_to_string("/proc/thread-self/io")
        .unwrap()
        .lines()
        .filter_map(|line| {
            line.strip_prefix("rchar: ")
                .or_else(|| line.strip_prefix("wchar: "))
        })
        .map(|count| count.parse::<u64>().unwrap())
        .sum()
}

#[cfg(not(target_os = "linux"))]
fn thread_io_bytes() -> u64 {
    0
}

fn request_line() -> String {
    format!(
        "{}\n",
        json!({"type": "user.message", "data": {"content": REQUEST}})
    )
}

/// About 20 MiB of transcript with no user entry.
fn assistant_lines() -> String {
    let line = json!({"type": "assistant.message", "data": {"content": "x".repeat(1000)}});
    format!("{line}\n").repeat(20_000)
}

/// Run the hook with its state under `home`.
fn compact(home: &Path, session: &str, transcript: &Path, extra: Value) -> Value {
    let _guard = env_lock()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let _state = crate::test_support::isolate_state_home(home);
    PreCompactHook
        .process(HookInput::PreCompact {
            session_id: Some(session.to_string()),
            transcript_path: Some(transcript.to_path_buf()),
            extra,
        })
        .unwrap()
}

fn session_logs(home: &Path, session: &str) -> PathBuf {
    home.join(".amplihack/runtime/sessions")
        .join(session)
        .join("logs")
}

#[test]
fn compaction_records_the_transcript_and_leaves_an_old_copy_alone() {
    let dir = tempfile::tempdir().unwrap();
    let transcript = dir.path().join("input.jsonl");
    fs::write(&transcript, request_line() + &assistant_lines()).unwrap();
    let logs = session_logs(dir.path(), "large");
    fs::create_dir_all(&logs).unwrap();
    let old_copy = logs.join("transcript_pre_compact.jsonl");
    fs::write(&old_copy, "an earlier copy\n").unwrap();
    let old_time = fs::metadata(&old_copy).unwrap().modified().unwrap();

    let before = thread_io_bytes();
    let result = compact(dir.path(), "large", &transcript, Value::Null);
    let io = thread_io_bytes() - before;

    assert_eq!(result, json!({}));
    assert!(io < 1024 * 1024, "the hook read and wrote {io} bytes");
    let metadata = last_metadata(&logs);
    assert_eq!(metadata["event"], "pre_compact");
    assert_eq!(metadata["transcript_path"].as_str(), transcript.to_str());
    assert_eq!(
        metadata["transcript_bytes"].as_u64(),
        Some(fs::metadata(&transcript).unwrap().len())
    );
    assert_eq!(metadata["original_request_preserved"], true);
    assert_eq!(fs::read_to_string(&old_copy).unwrap(), "an earlier copy\n");
    assert_eq!(
        fs::metadata(&old_copy).unwrap().modified().unwrap(),
        old_time
    );
}

#[test]
fn a_saved_request_is_not_read_from_the_transcript_again() {
    let dir = tempfile::tempdir().unwrap();
    let transcript = dir.path().join("input.jsonl");
    fs::write(&transcript, assistant_lines() + &request_line()).unwrap();
    let payload = json!({"messages": [{"role": "user", "content": REQUEST}]});
    compact(dir.path(), "saved", &dir.path().join("none.jsonl"), payload);

    let before = thread_io_bytes();
    compact(dir.path(), "saved", &transcript, Value::Null);
    let io = thread_io_bytes() - before;

    assert!(io < 1024 * 1024, "the hook read and wrote {io} bytes");
    let metadata = last_metadata(&session_logs(dir.path(), "saved"));
    assert_eq!(metadata["original_request_preserved"], true);
}

#[test]
fn the_first_request_is_found_without_reading_the_rest() {
    let dir = tempfile::tempdir().unwrap();
    let transcript = dir.path().join("input.jsonl");
    let mut body = request_line().into_bytes();
    body.extend_from_slice(b"\xff\xfe not text\n");
    fs::write(&transcript, body).unwrap();

    compact(dir.path(), "partial", &transcript, Value::Null);

    let metadata = last_metadata(&session_logs(dir.path(), "partial"));
    assert_eq!(metadata["original_request_preserved"], true);
}

#[test]
fn a_transcript_with_no_readable_length_is_recorded_without_one() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a-file");
    fs::write(&file, "").unwrap();

    // Missing, and unreadable because a parent is not a directory.
    for transcript in [dir.path().join("missing.jsonl"), file.join("t.jsonl")] {
        let result = compact(dir.path(), "no-length", &transcript, Value::Null);

        assert_eq!(result, json!({}));
        let metadata = last_metadata(&session_logs(dir.path(), "no-length"));
        assert_eq!(metadata["transcript_path"].as_str(), transcript.to_str());
        assert_eq!(metadata.get("transcript_bytes"), Some(&Value::Null));
    }
}

#[test]
fn pre_compact_preserves_original_request_from_conversation_payload() {
    let _guard = env_lock()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let _state = crate::test_support::isolate_state_home(home.path());
    let sessions = home.path().join(".amplihack/runtime/sessions");
    let cwd = crate::test_support::CwdGuard::set(dir.path()).unwrap();

    let hook = PreCompactHook;
    let result = hook
        .process(HookInput::PreCompact {
            session_id: Some("compact-session".to_string()),
            transcript_path: None,
            extra: serde_json::json!({
                "trigger": "token_limit",
                "conversation": [
                    {
                        "role": "user",
                        "content": "Implement complete hook parity. Do not regress tests. Ensure every user-visible hook output matches Python."
                    }
                ]
            }),
        })
        .unwrap();

    drop(cwd);

    assert_eq!(result, json!({}));
    let logs = sessions.join("compact-session/logs");
    let metadata = last_metadata(&logs);
    assert_eq!(metadata["original_request_preserved"], true);
    assert_eq!(metadata["compaction_trigger"], "token_limit");
    assert!(logs.join("ORIGINAL_REQUEST.md").exists());
    assert!(logs.join("original_request.json").exists());
}

#[test]
fn pre_compact_preserves_original_request_from_transcript_jsonl() {
    let _guard = env_lock()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let _state = crate::test_support::isolate_state_home(home.path());
    let sessions = home.path().join(".amplihack/runtime/sessions");
    let cwd = crate::test_support::CwdGuard::set(dir.path()).unwrap();

    let transcript = dir.path().join("copilot-events.jsonl");
    fs::write(
        &transcript,
        concat!(
            "{\"type\":\"user.message\",\"data\":{\"content\":\"Implement complete hook parity. Do not regress tests. Ensure every user-visible hook output matches Python.\"}}\n",
            "{\"type\":\"assistant.message\",\"data\":{\"content\":\"Working on it.\"}}\n"
        ),
    )
    .unwrap();

    let hook = PreCompactHook;
    let result = hook
        .process(HookInput::PreCompact {
            session_id: Some("compact-transcript".to_string()),
            transcript_path: Some(transcript),
            extra: Value::Null,
        })
        .unwrap();

    drop(cwd);

    assert_eq!(result, json!({}));
    let logs = sessions.join("compact-transcript/logs");
    assert_eq!(last_metadata(&logs)["original_request_preserved"], true);
    assert!(logs.join("ORIGINAL_REQUEST.md").exists());
}
