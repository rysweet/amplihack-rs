use anyhow::Result;
use sha2::{Digest, Sha256};

use super::backend;
use super::prompt_context::{
    resolve_runtime_memory_backend_choice, retrieve_prompt_context_memories_from_backend,
};
use super::types::{BackendChoice, PromptContextMemory, SessionLearningRecord};

pub fn retrieve_prompt_context_memories(
    session_id: &str,
    query_text: &str,
    token_budget: usize,
) -> Result<Vec<PromptContextMemory>> {
    if session_id.trim().is_empty() || query_text.trim().is_empty() || token_budget == 0 {
        return Ok(Vec::new());
    }

    let choice = resolve_runtime_memory_backend_choice()?;
    retrieve_prompt_context_memories_from_backend(choice, session_id, query_text, token_budget)
}

pub(crate) fn build_memory_id(record: &SessionLearningRecord, timestamp: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(record.session_id.as_bytes());
    hasher.update(b"\0");
    hasher.update(record.agent_id.as_bytes());
    hasher.update(b"\0");
    hasher.update(record.content.as_bytes());
    hasher.update(b"\0");
    hasher.update(timestamp.as_bytes());
    let digest = hasher.finalize();
    format!("mem-{digest:x}")
}

fn heuristic_importance(content: &str) -> i64 {
    // Byte length as a proxy for character count — same result for ASCII,
    // slight overestimate for multibyte UTF-8, and O(1).
    let len = content.trim().len();
    match len {
        0..=99 => 5,
        100..=199 => 6,
        _ => 7,
    }
}

/// The most characters one learning keeps of its content and of its task.
///
/// The task is the session's first prompt. Uncapped, it made each record as
/// large as that prompt, and the store rewrote it at every stop (#3694).
pub(crate) const LEARNING_TEXT_CHARS: usize = 500;

pub(super) fn build_learning_record(
    session_id: &str,
    agent_id: &str,
    content: &str,
    task: Option<&str>,
    success: bool,
) -> Option<SessionLearningRecord> {
    let trimmed = content.trim();
    if trimmed.len() < 10 {
        return None;
    }

    let summary = trimmed
        .chars()
        .take(LEARNING_TEXT_CHARS)
        .collect::<String>();
    let task = task
        .unwrap_or_default()
        .chars()
        .take(LEARNING_TEXT_CHARS)
        .collect::<String>();
    let title = summary.chars().take(50).collect::<String>();
    let project_id =
        std::env::var("AMPLIHACK_PROJECT_ID").unwrap_or_else(|_| "amplihack".to_string());
    Some(SessionLearningRecord {
        session_id: session_id.to_string(),
        agent_id: agent_id.to_string(),
        content: format!("Agent {agent_id}: {summary}"),
        title: title.trim().to_string(),
        importance: heuristic_importance(trimmed),
        metadata: serde_json::json!({
            "new_memory_type": "semantic",
            "tags": ["learning", "session_end"],
            "task": task,
            "success": success,
            "project_id": project_id,
            "agent_type": agent_id,
        }),
    })
}

/// One learning from a session stop, before it is stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionLearning<'a> {
    pub agent_id: &'a str,
    pub content: &'a str,
    pub task: Option<&'a str>,
    pub success: bool,
}

/// Store the learnings of one session stop with one open of the store.
///
/// The store is opened once, so a stop with several learnings makes one
/// checkpoint, not one per learning. When no learning is long enough to
/// keep, the store is not opened.
///
/// Returns one result per learning, in order. `Ok(Some(id))` names a new
/// record. `Ok(None)` means no new record: the learning was too short, or
/// the store already holds the same agent and content. The outer error is a
/// failure to resolve or open the store.
pub fn store_session_learnings(
    session_id: &str,
    learnings: &[SessionLearning<'_>],
) -> Result<Vec<Result<Option<String>>>> {
    let records = learnings
        .iter()
        .map(|learning| {
            build_learning_record(
                session_id,
                learning.agent_id,
                learning.content,
                learning.task,
                learning.success,
            )
        })
        .collect::<Vec<_>>();
    if records.iter().all(Option::is_none) {
        return Ok(records.iter().map(|_| Ok(None)).collect());
    }

    let choice = resolve_runtime_memory_backend_choice()?;
    let backend = backend::open_learning_backend(choice)?;
    Ok(records
        .iter()
        .map(|record| match record {
            Some(record) => backend.store_session_learning(record),
            None => Ok(None),
        })
        .collect())
}

pub fn store_session_learning(
    session_id: &str,
    agent_id: &str,
    content: &str,
    task: Option<&str>,
    success: bool,
) -> Result<Option<String>> {
    let Some(record) = build_learning_record(session_id, agent_id, content, task, success) else {
        return Ok(None);
    };

    let choice = resolve_runtime_memory_backend_choice()?;
    store_learning_with_backend(choice, &record)
}

pub(super) fn store_learning_with_backend(
    choice: BackendChoice,
    record: &SessionLearningRecord,
) -> Result<Option<String>> {
    backend::open_learning_backend(choice)?.store_session_learning(record)
}
