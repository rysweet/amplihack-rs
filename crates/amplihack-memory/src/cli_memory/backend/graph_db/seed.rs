//! Test seeding: learnings written straight into a graph store at a path,
//! without going through `HOME` or the environment.

use super::super::super::*;
use super::handle::GraphDbHandle;
use super::learning::store_learning_graph_with_conn;
use super::schema::init_graph_backend_schema;
use anyhow::Result;
use std::path::Path;

/// One learning to seed. `task` goes into the metadata as given, with no
/// cap, as stores written before the cap hold it.
#[derive(Debug, Clone, Copy)]
pub struct SeedLearning<'a> {
    pub session_id: &'a str,
    pub agent_id: &'a str,
    pub content: &'a str,
    pub task: &'a str,
}

/// Store `learnings` in the graph store at `path` in one open, the way the
/// session-stop hook stores them. With `checkpoint_each`, run a checkpoint
/// after each learning, as a store written by one stop per open has had.
///
/// Returns the new record's id for each learning, or `None` where the store
/// already held it.
pub fn seed_graph_learnings(
    path: &Path,
    learnings: &[SeedLearning<'_>],
    checkpoint_each: bool,
) -> Result<Vec<Option<String>>> {
    let handle = GraphDbHandle::open_at_path(path)?;
    handle.with_initialized_conn(init_graph_backend_schema, |conn| {
        let mut ids = Vec::new();
        for learning in learnings {
            let record = seed_record(learning);
            ids.push(store_learning_graph_with_conn(conn, &record, |_| Ok(()))?);
            if checkpoint_each {
                conn.query("CHECKPOINT")?;
            }
        }
        Ok(ids)
    })
}

/// The record the session-stop hook would build for `learning`, with its
/// task uncut.
pub(super) fn seed_record(learning: &SeedLearning<'_>) -> SessionLearningRecord {
    SessionLearningRecord {
        session_id: learning.session_id.to_string(),
        agent_id: learning.agent_id.to_string(),
        content: learning.content.to_string(),
        title: learning.content.chars().take(50).collect(),
        importance: 6,
        metadata: serde_json::json!({
            "new_memory_type": "semantic",
            "tags": ["learning", "session_end"],
            "task": learning.task,
        }),
    }
}
