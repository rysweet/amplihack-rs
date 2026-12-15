//! Issue #3694: the size of the memory graph store follows what it holds.
//!
//! Every store here lives in a temporary folder. Tests that resolve the store
//! through the environment hold the crate's env lock and point both path
//! overrides into their own folder.

use super::GraphDbHandle;
use super::handle::GRAPH_DB_BUFFER_POOL_ENV;
use super::queries::delete_graph_session_with_conn;
use super::seed::{SeedLearning, seed_graph_learnings};
use crate::cli_memory::learning::{SessionLearning, store_session_learnings};
use crate::cli_memory::store_status::{existing_sidecars, graph_store_status};
use crate::test_support::home_env_lock;
use anyhow::Result;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

const GRAPH_VARS: [&str; 5] = [
    "HOME",
    "AMPLIHACK_GRAPH_DB_PATH",
    "AMPLIHACK_KUZU_DB_PATH",
    "AMPLIHACK_MEMORY_BACKEND",
    GRAPH_DB_BUFFER_POOL_ENV,
];

/// `HOME` and the graph override in a temporary folder, the old alias
/// override and the buffer pool setting removed and the graph-db backend
/// chosen, all restored on drop.
pub(super) struct GraphEnv {
    pub(super) store: PathBuf,
    previous: Vec<(&'static str, Option<OsString>)>,
    _dir: tempfile::TempDir,
    _lock: std::sync::MutexGuard<'static, ()>,
}

impl GraphEnv {
    pub(super) fn new() -> Self {
        let lock = home_env_lock().lock().unwrap_or_else(|p| p.into_inner());
        let dir = tempfile::tempdir().expect("temporary folder");
        let store = dir.path().join(".amplihack").join("memory_graph.db");
        let previous = GRAPH_VARS
            .iter()
            .map(|name| (*name, std::env::var_os(name)))
            .collect();
        // SAFETY: edition 2024 requires unsafe; tests serialise via the env lock.
        unsafe {
            std::env::set_var("HOME", dir.path());
            std::env::set_var("AMPLIHACK_GRAPH_DB_PATH", &store);
            std::env::remove_var("AMPLIHACK_KUZU_DB_PATH");
            std::env::remove_var(GRAPH_DB_BUFFER_POOL_ENV);
            std::env::set_var("AMPLIHACK_MEMORY_BACKEND", "graph-db");
        }
        Self {
            store,
            previous,
            _dir: dir,
            _lock: lock,
        }
    }
}

impl Drop for GraphEnv {
    fn drop(&mut self) {
        for (name, value) in self.previous.drain(..) {
            // SAFETY: the env lock is still held; it drops after this.
            unsafe {
                match value {
                    Some(value) => std::env::set_var(name, value),
                    None => std::env::remove_var(name),
                }
            }
        }
    }
}

/// The main file and every sidecar, in bytes; 0 when there is no store.
pub(super) fn store_bytes(store: &Path) -> u64 {
    let main = fs::metadata(store).map(|meta| meta.len()).unwrap_or(0);
    let sidecars = existing_sidecars(store)
        .expect("sidecars readable")
        .iter()
        .map(|(_, bytes)| bytes)
        .sum::<u64>();
    main + sidecars
}

pub(super) fn records(store: &Path) -> u64 {
    graph_store_status(store)
        .expect("status")
        .expect("store exists")
        .records
}

pub(super) fn semantic_contents(store: &Path, session_id: &str) -> Result<Vec<String>> {
    let handle = GraphDbHandle::open_at_path(store)?;
    let memories = handle.with_conn(|conn| {
        super::queries::query_graph_memories_for_session(conn, session_id, None)
    })?;
    Ok(memories.into_iter().map(|memory| memory.content).collect())
}

fn semantic_count(store: &Path) -> Result<i64> {
    let handle = GraphDbHandle::open_at_path(store)?;
    handle.with_conn(|conn| {
        let rows = super::graph_rows(conn, "MATCH (m:SemanticMemory) RETURN COUNT(m)", vec![])?;
        super::graph_i64(rows.first().and_then(|row| row.first()))
    })
}

const STOP_TEXT: &str = "user: find why the build fails\n\nassistant: the lock file was stale";

fn one_stop() -> Vec<SessionLearning<'static>> {
    ["general", "analyzer"]
        .into_iter()
        .map(|agent_id| SessionLearning {
            agent_id,
            content: STOP_TEXT,
            task: Some("find why the build fails"),
            success: true,
        })
        .collect()
}

#[test]
fn a_repeated_stop_of_one_session_adds_no_record_and_no_bytes() -> Result<()> {
    let env = GraphEnv::new();

    let before = store_bytes(&env.store);
    let first = store_session_learnings("session-a", &one_stop())?;
    let after_first = store_bytes(&env.store);
    let records_first = records(&env.store);
    let second = store_session_learnings("session-a", &one_stop())?;
    let after_second = store_bytes(&env.store);

    assert!(first.iter().all(|stored| matches!(stored, Ok(Some(_)))));
    assert!(second.iter().all(|stored| matches!(stored, Ok(None))));
    assert_eq!(records(&env.store), records_first);
    let first_growth = after_first - before;
    let second_growth = after_second - after_first;
    assert!(second_growth < first_growth);
    assert_eq!(second_growth, 0);
    Ok(())
}

#[test]
fn the_same_learning_from_another_session_is_held_once() -> Result<()> {
    let env = GraphEnv::new();

    store_session_learnings("session-a", &one_stop())?;
    let records_first = records(&env.store);
    let stored = store_session_learnings("session-b", &one_stop())?;

    assert!(stored.iter().all(|stored| matches!(stored, Ok(None))));
    assert_eq!(semantic_count(&env.store)?, 2);
    // One new node: the second session itself.
    assert_eq!(records(&env.store), records_first + 1);
    let contents = semantic_contents(&env.store, "session-b")?;
    assert_eq!(contents.len(), 2);
    assert!(contents.iter().all(|content| content.contains(STOP_TEXT)));
    Ok(())
}

#[test]
fn removing_one_session_keeps_a_learning_another_session_shares() -> Result<()> {
    let env = GraphEnv::new();
    store_session_learnings("session-a", &one_stop())?;
    store_session_learnings("session-b", &one_stop())?;

    let handle = GraphDbHandle::open_at_path(&env.store)?;
    assert!(handle.with_conn(|conn| delete_graph_session_with_conn(conn, "session-a"))?);
    drop(handle);
    assert_eq!(semantic_count(&env.store)?, 2);
    assert_eq!(semantic_contents(&env.store, "session-b")?.len(), 2);

    let handle = GraphDbHandle::open_at_path(&env.store)?;
    assert!(handle.with_conn(|conn| delete_graph_session_with_conn(conn, "session-b"))?);
    drop(handle);
    assert_eq!(semantic_count(&env.store)?, 0);
    Ok(())
}

#[test]
fn a_stop_with_no_learning_long_enough_does_not_create_the_store() -> Result<()> {
    let env = GraphEnv::new();
    let short = [SessionLearning {
        agent_id: "general",
        content: "ok",
        task: None,
        success: true,
    }];

    let stored = store_session_learnings("session-a", &short)?;

    assert!(matches!(stored.as_slice(), [Ok(None)]));
    assert!(!env.store.exists());
    Ok(())
}

#[test]
fn the_task_is_kept_to_as_many_characters_as_the_content() {
    let task = "é".repeat(20_000);
    let record = crate::cli_memory::learning::build_learning_record(
        "session-a",
        "general",
        STOP_TEXT,
        Some(&task),
        true,
    )
    .expect("record");

    let kept = record.metadata["task"].as_str().expect("task is text");
    assert_eq!(
        kept.chars().count(),
        crate::cli_memory::learning::LEARNING_TEXT_CHARS
    );
}

/// `count` sessions of one learning each with a `task_bytes` task, with a
/// checkpoint after each, as one stop per open writes them.
pub(super) fn grow_store(store: &Path, count: usize, task_bytes: usize) -> Result<Vec<String>> {
    let task = "t".repeat(task_bytes);
    let sessions = (0..count)
        .map(|i| format!("session-{i}"))
        .collect::<Vec<_>>();
    let contents = (0..count)
        .map(|i| format!("Agent general: learning number {i} about the build"))
        .collect::<Vec<_>>();
    let learnings = sessions
        .iter()
        .zip(&contents)
        .map(|(session_id, content)| SeedLearning {
            session_id,
            agent_id: "general",
            content,
            task: &task,
        })
        .collect::<Vec<_>>();
    seed_graph_learnings(store, &learnings, true)?;
    Ok(sessions)
}

/// Files beside `store` other than the store and its backups.
pub(super) fn leftovers(dir: &Path, store: &Path) -> Vec<String> {
    let name = store.file_name().unwrap().to_string_lossy().into_owned();
    let mut left = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|entry| *entry != name && !entry.starts_with(&format!("{name}.backup-")))
        .collect::<Vec<_>>();
    left.sort();
    left
}

#[test]
fn status_of_an_absent_store_creates_nothing() -> Result<()> {
    let _env = GraphEnv::new();
    let dir = tempfile::tempdir()?;
    let store = dir.path().join(".amplihack").join("memory_graph.db");

    assert_eq!(graph_store_status(&store)?, None);
    assert_eq!(fs::read_dir(dir.path())?.count(), 0);
    Ok(())
}

#[test]
fn status_reports_the_main_file_bytes_and_counts_without_writing() -> Result<()> {
    let _env = GraphEnv::new();
    let dir = tempfile::tempdir()?;
    let store = dir.path().join("memory_graph.db");
    grow_store(&store, 3, 100)?;
    let bytes_before = fs::read(&store)?;
    let modified_before = fs::metadata(&store)?.modified()?;

    let status = graph_store_status(&store)?.expect("store exists");

    assert_eq!(status.main_bytes, bytes_before.len() as u64);
    // Three sessions, one agent and three learnings; one link per learning.
    assert_eq!(status.records, 7);
    assert_eq!(status.relationships, 3);
    assert_eq!(status.total_bytes(), store_bytes(&store));
    assert!(
        fs::read(&store)? == bytes_before,
        "the store's bytes changed"
    );
    assert_eq!(fs::metadata(&store)?.modified()?, modified_before);
    assert_eq!(leftovers(dir.path(), &store), Vec::<String>::new());
    Ok(())
}
