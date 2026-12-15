//! Issue #3694: `memory compact` gives back the space of removed records and
//! keeps a copy of the store first. Every store lives in a temporary folder
//! and is reached by its path.
//!
//! Each test that builds a store holds the crate's env lock through
//! `GraphEnv`, with the buffer pool setting cleared, because
//! `graph_store_status` reads that setting from the process environment and
//! another test may have set it (#3831).

use super::GraphDbHandle;
use super::handle::GRAPH_DB_BUFFER_POOL_ENV;
use super::queries::delete_graph_session_with_conn;
use super::seed::{SeedLearning, seed_graph_learnings};
use super::store_size_tests::{GraphEnv, grow_store, leftovers, semantic_contents};
use crate::cli_memory::compact::{compact_graph_store, compact_graph_store_with};
use crate::cli_memory::store_status::{existing_sidecars, graph_store_status};
use crate::test_support::env_lock;
use anyhow::{Context, Result};
use std::ffi::OsString;
use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::SystemTime;

#[test]
fn compaction_gives_back_the_space_of_removed_records() -> Result<()> {
    let _env = GraphEnv::new();
    let dir = tempfile::tempdir()?;
    let store = dir.path().join("memory_graph.db");
    let sessions = grow_store(&store, 12, 20_000)?;
    let (removed, kept) = sessions.split_at(sessions.len() - 2);
    let size_full = fs::metadata(&store)?.len();
    let handle = GraphDbHandle::open_at_path(&store)?;
    handle.with_conn(|conn| {
        for session_id in removed {
            assert!(delete_graph_session_with_conn(conn, session_id)?);
        }
        Ok(())
    })?;
    drop(handle);
    let kept_before = kept
        .iter()
        .map(|session_id| semantic_contents(&store, session_id))
        .collect::<Result<Vec<_>>>()?;
    let size_before = fs::metadata(&store)?.len();
    // Removing records gives no space back by itself.
    assert!(size_before >= size_full);
    let status_before = graph_store_status(&store)?.expect("store exists");
    let backup = dir.path().join("memory_graph.db.backup-test");

    let report = compact_graph_store(&store, &backup)?;

    let size_after = fs::metadata(&store)?.len();
    assert!(
        size_after < size_before,
        "{size_after} is not below {size_before}"
    );
    assert_eq!(report.bytes_before, size_before);
    assert_eq!(report.bytes_after, size_after);
    let status_after = graph_store_status(&store)?.expect("store exists");
    assert_eq!(status_after.records, status_before.records);
    assert_eq!(status_after.relationships, status_before.relationships);
    assert_eq!(report.records, status_before.records);
    let kept_after = kept
        .iter()
        .map(|session_id| semantic_contents(&store, session_id))
        .collect::<Result<Vec<_>>>()?;
    assert_eq!(kept_after, kept_before);
    assert!(kept_after.iter().all(|contents| contents.len() == 1));
    assert_eq!(fs::metadata(&backup)?.len(), size_before);
    assert!(existing_sidecars(&store)?.is_empty());
    assert!(existing_sidecars(&backup)?.is_empty());
    assert_eq!(leftovers(dir.path(), &store), Vec::<String>::new());
    Ok(())
}

#[test]
fn compaction_with_the_backup_path_taken_fails_and_keeps_the_store() -> Result<()> {
    let _env = GraphEnv::new();
    let dir = tempfile::tempdir()?;
    let store = dir.path().join("memory_graph.db");
    grow_store(&store, 3, 100)?;
    let bytes_before = fs::read(&store)?;
    let backup = dir.path().join("memory_graph.db.backup-test");
    fs::create_dir(&backup)?;

    let result = compact_graph_store(&store, &backup);

    assert!(result.is_err());
    assert!(
        fs::read(&store)? == bytes_before,
        "the store's bytes changed"
    );
    assert!(backup.is_dir());
    assert_eq!(leftovers(dir.path(), &store), Vec::<String>::new());
    Ok(())
}

#[test]
fn compaction_keeps_multi_line_quoted_text_and_the_code_graph() -> Result<()> {
    let _env = GraphEnv::new();
    let dir = tempfile::tempdir()?;
    let store = dir.path().join("memory_graph.db");
    let content = "Agent general: line one\nline \"two\", 'three'; a\\b, \u{e9} \u{4e2d}\r\n|end|";
    let task = "a \"quoted\"\ntask, with commas;\tand a tab";
    let learning = SeedLearning {
        session_id: "session-q",
        agent_id: "general",
        content,
        task,
    };
    seed_graph_learnings(&store, &[learning], false)?;
    let json = dir.path().join("blarify.json");
    fs::write(
        &json,
        serde_json::json!({
            "files": [{"path": "src/example/module.py", "language": "python", "lines_of_code": 10}],
            "classes": [],
            "functions": [
                {"id": "func:one", "name": "one", "file_path": "src/example/module.py", "line_number": 1},
                {"id": "func:two", "name": "two", "file_path": "src/example/module.py", "line_number": 5}
            ],
            "imports": [],
            "relationships": [{"type": "CALLS", "source_id": "func:one", "target_id": "func:two"}]
        })
        .to_string(),
    )?;
    crate::cli_memory::code_graph::import_blarify_json(&json, Some(&store))?;
    let before = graph_store_status(&store)?.expect("store exists");

    let report = compact_graph_store(&store, &dir.path().join("memory_graph.db.backup-test"))?;

    // The code graph adds nodes and relationships beyond the one learning.
    assert!(before.records > 3 && before.relationships > 1, "{before:?}");
    assert_eq!(report.records, before.records);
    assert_eq!(report.relationships, before.relationships);
    let handle = GraphDbHandle::open_at_path(&store)?;
    let memories = handle.with_conn(|conn| {
        super::queries::query_graph_memories_for_session(conn, "session-q", None)
    })?;
    assert_eq!(memories.len(), 1);
    assert_eq!(memories[0].content, content);
    assert_eq!(memories[0].metadata["task"].as_str(), Some(task));
    Ok(())
}

#[cfg(unix)]
#[test]
fn compaction_keeps_the_store_private_and_makes_a_private_backup() -> Result<()> {
    let _env = GraphEnv::new();
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir()?;
    let store = dir.path().join("memory_graph.db");
    grow_store(&store, 3, 100)?;
    fs::set_permissions(&store, fs::Permissions::from_mode(0o600))?;
    let backup = dir.path().join("memory_graph.db.backup-test");

    compact_graph_store(&store, &backup)?;

    let mode = |path: &Path| fs::metadata(path).map(|meta| meta.permissions().mode() & 0o777);
    assert_eq!(mode(&store)?, 0o600);
    assert_eq!(mode(&backup)?, 0o600);
    Ok(())
}

const WRITER_STORE: &str = "AMPLIHACK_COMPACT_TEST_WRITER_STORE";
const WRITER_OUTCOME: &str = "AMPLIHACK_COMPACT_TEST_WRITER_OUTCOME";
const WRITER_TEST: &str = "cli_memory::backend::graph_db::compact_tests::writer_in_another_process";

/// The writer that `write_from_another_process` runs in a child process:
/// it opens the store for writing, as a session-stop hook does, stores one
/// learning and writes `stored`, or `refused: <error>`, to the outcome file.
/// Run by the harness without the variables, it does nothing.
#[test]
fn writer_in_another_process() -> Result<()> {
    let (Some(store), Some(outcome)) = (
        std::env::var_os(WRITER_STORE),
        std::env::var_os(WRITER_OUTCOME),
    ) else {
        return Ok(());
    };
    let learning = SeedLearning {
        session_id: "session-stopping-during-compaction",
        agent_id: "general",
        content: "Agent general: stored while compaction ran",
        task: "a task",
    };
    let result = match seed_graph_learnings(Path::new(&store), &[learning], false) {
        Ok(_) => "stored".to_string(),
        Err(error) => format!("refused: {error:#}"),
    };
    fs::write(outcome, result)?;
    Ok(())
}

/// Run `writer_in_another_process` against `store` in a child process and
/// return its outcome. A record lock does not keep out the process that
/// holds it, so the writer has to be another process.
fn write_from_another_process(store: &Path, scratch: &Path) -> Result<String> {
    let outcome = scratch.join("writer-outcome");
    if outcome.exists() {
        fs::remove_file(&outcome)?;
    }
    let output = Command::new(std::env::current_exe()?)
        .args(["--exact", WRITER_TEST, "--nocapture", "--test-threads=1"])
        .env(WRITER_STORE, store)
        .env(WRITER_OUTCOME, &outcome)
        .output()?;
    assert!(output.status.success(), "the writer failed: {output:?}");
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("1 passed"),
        "the writer did not run: {output:?}"
    );
    fs::read_to_string(&outcome).context("the writer wrote no outcome")
}

/// The size and modification time of `path`, read without opening it: an
/// open and close in this process would release the run's lock.
fn stat(path: &Path) -> Result<(u64, SystemTime)> {
    let meta = fs::metadata(path)?;
    Ok((meta.len(), meta.modified()?))
}

#[cfg(unix)]
#[test]
fn a_session_cannot_open_the_store_for_writing_while_compaction_holds_it() -> Result<()> {
    let _env = GraphEnv::new();
    let dir = tempfile::tempdir()?;
    let scratch = tempfile::tempdir()?;
    let store = dir.path().join("memory_graph.db");
    grow_store(&store, 3, 100)?;
    let before = graph_store_status(&store)?.expect("store exists");
    let backup = dir.path().join("memory_graph.db.backup-test");
    let mut outcomes = Vec::new();

    let report = compact_graph_store_with(&store, None, &backup, &mut || {
        let state = stat(&store)?;
        outcomes.push(write_from_another_process(&store, scratch.path())?);
        assert_eq!(stat(&store)?, state, "the store changed under the lock");
        Ok(())
    })?;

    assert_eq!(outcomes.len(), 1);
    assert!(
        outcomes[0].starts_with("refused: ") && outcomes[0].contains("lock"),
        "the writer was not refused by the lock: {}",
        outcomes[0]
    );
    assert_eq!(report.records, before.records);
    assert_eq!(report.relationships, before.relationships);
    let after = graph_store_status(&store)?.expect("store exists");
    assert_eq!(
        (after.records, after.relationships),
        (before.records, before.relationships)
    );
    assert!(existing_sidecars(&store)?.is_empty());
    assert_eq!(leftovers(dir.path(), &store), Vec::<String>::new());

    // The same writer, once compaction has ended, stores its learning in the
    // compacted store: it was refused by the lock and not by anything else.
    assert_eq!(
        write_from_another_process(&store, scratch.path())?,
        "stored"
    );
    let written = graph_store_status(&store)?.expect("store exists");
    assert!(written.records > after.records, "{written:?}");
    assert!(written.relationships > after.relationships, "{written:?}");
    Ok(())
}

/// Puts the buffer pool setting back under the env lock when dropped, also
/// when the test panics.
struct RestoreBufferPool(Option<OsString>);

impl Drop for RestoreBufferPool {
    fn drop(&mut self) {
        let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
        // SAFETY: edition 2024 requires unsafe; tests serialise via the env lock.
        unsafe {
            match self.0.take() {
                Some(value) => std::env::set_var(GRAPH_DB_BUFFER_POOL_ENV, value),
                None => std::env::remove_var(GRAPH_DB_BUFFER_POOL_ENV),
            }
        }
    }
}

/// Issue #3831: a compaction test passes while another test's invalid buffer
/// pool setting is in the process environment.
///
/// The setting is made under the env lock and left in place when the lock is
/// released, as another test's setting would be. Any other holder of the lock
/// in between restores it on release, so the compaction test always meets it
/// unless it takes the lock and clears the setting itself. While this runs,
/// other tests can see the setting too. That is harmless because every test
/// that reads it takes the lock and clears it.
#[test]
fn compaction_tests_do_not_see_a_buffer_pool_setting_left_by_another_test() {
    let _restore = {
        let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
        let previous = std::env::var_os(GRAPH_DB_BUFFER_POOL_ENV);
        // SAFETY: edition 2024 requires unsafe; tests serialise via the env lock.
        unsafe { std::env::set_var(GRAPH_DB_BUFFER_POOL_ENV, "1GiB") };
        RestoreBufferPool(previous)
    };

    let result = compaction_keeps_multi_line_quoted_text_and_the_code_graph();

    assert!(result.is_ok(), "{result:?}");
}
