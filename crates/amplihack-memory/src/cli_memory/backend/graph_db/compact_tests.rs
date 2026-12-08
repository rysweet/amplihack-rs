//! Issue #3694: `memory compact` gives back the space of removed records and
//! keeps a copy of the store first. Every store lives in a temporary folder
//! and is reached by its path, not through the environment.

use super::GraphDbHandle;
use super::queries::delete_graph_session_with_conn;
use super::seed::{SeedLearning, seed_graph_learnings};
use super::store_size_tests::{grow_store, leftovers, semantic_contents};
use crate::cli_memory::compact::compact_graph_store;
use crate::cli_memory::store_status::{existing_sidecars, graph_store_status};
use anyhow::Result;
use std::fs;
use std::path::Path;

#[test]
fn compaction_gives_back_the_space_of_removed_records() -> Result<()> {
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
    assert_eq!(leftovers(dir.path(), &store), Vec::<String>::new());
    Ok(())
}

#[test]
fn compaction_with_the_backup_path_taken_fails_and_keeps_the_store() -> Result<()> {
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
