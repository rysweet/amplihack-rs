//! Issue #3720: at each session stop, the memory graph store grows by about
//! what the stop adds, not by what the store already holds, and each stop
//! still stores its learnings.
//!
//! The store lives in a temporary folder and is reached through the
//! environment, as the session-stop hook reaches it.

use super::GraphDbHandle;
use super::queries::query_graph_memories_for_session;
use super::seed::{SeedLearning, seed_graph_learnings};
use super::store_size_tests::{GraphEnv, records, store_bytes};
use crate::cli_memory::compact::compact_graph_store;
use crate::cli_memory::learning::{LEARNING_TEXT_CHARS, SessionLearning, store_session_learnings};
use anyhow::{Context, Result};
use std::collections::HashSet;
use std::fs;
use std::path::Path;

/// Records in the store before the measured stops.
///
/// Without the fix the store grows at each stop by about 200 bytes for each
/// record it holds, so the record count sets how far it overshoots the bound.
const SEEDED_RECORDS: usize = 1_000;

/// Measured stops, each a new session with two learnings.
const STOPS: usize = 40;

/// Bytes the store may hold above a compacted copy, whatever the stops.
///
/// Measured: after the seed, which is written with one checkpoint, the first
/// two stops grew the store by 3.0 MB, with and without the fix, as the store
/// made room for a second copy of the columns a checkpoint rewrites.
const FIXED_ALLOWANCE_BYTES: u64 = 3_670_016;

/// Bytes the store may grow at each stop beyond the fixed allowance.
///
/// Measured over these 40 stops, beyond the first 3.0 MB: 27 KB per stop
/// with the fix, of which about 13 KB is the records the stop adds, and
/// 200 KB per stop without it. The allowance is more than twice the first
/// and less than a third of the second.
const PER_STOP_ALLOWANCE_BYTES: u64 = 65_536;

const AGENTS: [&str; 2] = ["general", "analyzer"];

const FILLER: &str = "the lock file was stale after the toolchain moved, so cargo resolved an \
older release of the engine crate and the link step failed; removing the lock entry and building \
again fixed it, and the same fix applies whenever the pinned toolchain changes under a worktree \
that still holds an old lock file, which happens after a base merge that bumps the toolchain";

/// A learning text of more than 500 characters, different for each `kind`
/// and `i`.
fn learning_text(kind: &str, i: usize) -> String {
    format!("user: {kind} {i}: find why the build fails\n\nassistant: {FILLER}; {FILLER}")
}

/// A first prompt of 230 characters, as in the stops measured on #3694.
fn task_text(kind: &str, i: usize) -> String {
    let mut task = format!("{kind} {i}: find why the build fails on the main branch, and ");
    while task.len() < 230 {
        task.push_str("say what changed ");
    }
    task.truncate(230);
    task
}

/// The main file's bytes after compacting a copy of `store`, made in the
/// same temporary folder. The store itself is not changed.
fn fresh_bytes(store: &Path) -> Result<u64> {
    let home = store
        .parent()
        .and_then(Path::parent)
        .context("store has a parent folder")?;
    let copy_dir = home.join("compacted-copy");
    fs::create_dir_all(&copy_dir)?;
    let copy = copy_dir.join("memory_graph.db");
    fs::copy(store, &copy)?;
    let report = compact_graph_store(&copy, &copy_dir.join("memory_graph.db.backup"))?;
    Ok(report.bytes_after)
}

/// Seed `SEEDED_RECORDS` learnings with one checkpoint, as `memory compact`
/// leaves a store. Both agents are in the store before the first stop, so a
/// stop adds its session node and one node per learning.
///
/// A checkpoint after each learning in the same open would let the engine
/// merge the space each checkpoint frees, which one open per stop does not
/// do, so the unchanged store would start with space to spare.
fn seed(store: &Path) -> Result<()> {
    let texts = (0..SEEDED_RECORDS)
        .map(|i| {
            let agent_id = AGENTS[i % AGENTS.len()];
            (
                format!("seed-session-{i}"),
                agent_id,
                format!("Agent {agent_id}: {}", learning_text("seed", i)),
                task_text("seed", i),
            )
        })
        .collect::<Vec<_>>();
    let learnings = texts
        .iter()
        .map(|(session_id, agent_id, content, task)| SeedLearning {
            session_id,
            agent_id,
            content,
            task,
        })
        .collect::<Vec<_>>();
    seed_graph_learnings(store, &learnings, false)?;
    Ok(())
}

#[test]
fn many_stops_on_a_store_with_many_records_store_each_learning_within_a_bound() -> Result<()> {
    let env = GraphEnv::new();
    seed(&env.store)?;
    let mut count = records(&env.store);

    let mut ids = HashSet::new();
    for stop in 0..STOPS {
        let content = learning_text("stop", stop);
        let task = task_text("stop", stop);
        let learnings = AGENTS.map(|agent_id| SessionLearning {
            agent_id,
            content: &content,
            task: Some(&task),
            success: true,
        });

        let stored = store_session_learnings(&format!("stop-session-{stop}"), &learnings)?;

        for result in &stored {
            match result {
                Ok(Some(id)) => assert!(ids.insert(id.clone()), "stop {stop}: {id} repeated"),
                other => panic!("stop {stop}: a learning was not stored: {other:?}"),
            }
        }
        // The session node and one node per learning.
        let after = records(&env.store);
        assert_eq!(after, count + 1 + AGENTS.len() as u64, "stop {stop}");
        count = after;
    }

    let handle = GraphDbHandle::open_at_path(&env.store)?;
    handle.with_conn(|conn| {
        for stop in 0..STOPS {
            let memories =
                query_graph_memories_for_session(conn, &format!("stop-session-{stop}"), None)?;
            let text = learning_text("stop", stop)
                .chars()
                .take(LEARNING_TEXT_CHARS)
                .collect::<String>();
            let mut contents = memories
                .into_iter()
                .map(|memory| memory.content)
                .collect::<Vec<_>>();
            contents.sort();
            let mut expected = AGENTS
                .map(|agent_id| format!("Agent {agent_id}: {text}"))
                .to_vec();
            expected.sort();
            assert_eq!(contents, expected, "stop {stop}");
        }
        Ok(())
    })?;
    drop(handle);

    let main_bytes = fs::metadata(&env.store)?.len();
    let total_bytes = store_bytes(&env.store);
    let bound =
        fresh_bytes(&env.store)? + FIXED_ALLOWANCE_BYTES + STOPS as u64 * PER_STOP_ALLOWANCE_BYTES;
    assert!(main_bytes <= bound, "main file {main_bytes} > {bound}");
    assert!(total_bytes <= bound, "store {total_bytes} > {bound}");
    Ok(())
}
