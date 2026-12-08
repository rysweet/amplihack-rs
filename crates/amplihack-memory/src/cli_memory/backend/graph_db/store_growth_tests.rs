//! Issue #3720: at each session stop, the memory graph store grows by about
//! what the stop adds, not by what the store already holds, and each stop
//! still stores its learnings.
//!
//! The store lives in a temporary folder and is reached through the
//! environment, as the session-stop hook reaches it.

use super::GraphDbHandle;
use super::handle::GRAPH_DB_BUFFER_POOL_ENV;
use super::learning::store_learning_graph_with_conn;
use super::queries::query_graph_memories_for_session;
use super::schema::init_graph_backend_schema;
use super::seed::{SeedLearning, seed_graph_learnings, seed_record};
use super::store_size_tests::{GraphEnv, records, store_bytes};
use crate::cli_memory::backend::open_runtime_backend;
use crate::cli_memory::compact::compact_graph_store;
use crate::cli_memory::learning::{LEARNING_TEXT_CHARS, SessionLearning, store_session_learnings};
use crate::cli_memory::store_status::graph_store_status;
use crate::cli_memory::types::BackendChoice;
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
/// After the seed, which is written with one checkpoint, the first stops
/// make room for a second copy of the columns a checkpoint rewrites. Measured
/// with the fix, the store held 3.5 MB to 4.3 MB more than a compacted copy
/// after these 40 stops, in eight runs with the engine on 4 or 72 threads.
/// Over 160 stops the difference reached 4.25 MB at stop 80 and then fell,
/// as the file kept its size while the records grew. Without the fix the
/// difference was 10.9 MB after 40 stops, in four runs.
const FIXED_ALLOWANCE_BYTES: u64 = 5 << 20;

/// Bytes the bound grows at each stop: one 4 KiB page.
///
/// The compacted copy already counts the records each stop adds, and with
/// the fix the store's size above that copy stops rising, so the bound needs
/// little room per stop. Without the fix the store grew by about 215 KB at
/// each stop after the sixth.
const PER_STOP_ALLOWANCE_BYTES: u64 = 4_096;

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

/// A buffer pool far below the 1 GiB default, set through the variable the
/// code reads.
///
/// Measured: on a store of 10 records, the queries of a stop failed with a
/// pool of 16 MiB and succeeded with 24 MiB. The figures were the same with
/// the engine's thread count set to 72, 144 and 288, so the floor does not
/// rise with a host's threads. This test passed with each of those thread
/// counts. The test uses 64 MiB, more than twice the floor.
const SMALL_POOL_BYTES: u64 = 64 << 20;

/// Records seeded for the small pool, each with a task of `LONG_TASK_BYTES`,
/// as stores written before the task was cut can hold. Together they hold
/// about 235 MB, more than three times the pool.
const LONG_TASK_RECORDS: usize = 900;
const LONG_TASK_BYTES: usize = 250_000;

/// Seed `LONG_TASK_RECORDS` learnings in one transaction, which takes less
/// time than one transaction for each and leaves the store with no free
/// space, so that its size is what its records need.
fn seed_long_tasks(store: &Path) -> Result<()> {
    let texts = (0..LONG_TASK_RECORDS)
        .map(|i| {
            let agent_id = AGENTS[i % AGENTS.len()];
            let mut task = task_text("seed", i);
            while task.len() < LONG_TASK_BYTES {
                task.push_str(FILLER);
            }
            (
                format!("seed-session-{i}"),
                agent_id,
                format!("Agent {agent_id}: {}", learning_text("seed", i)),
                task,
            )
        })
        .collect::<Vec<_>>();
    let handle = GraphDbHandle::open_at_path(store)?;
    handle.with_initialized_conn(init_graph_backend_schema, |conn| {
        conn.query("BEGIN TRANSACTION")?;
        for (session_id, agent_id, content, task) in &texts {
            let learning = SeedLearning {
                session_id,
                agent_id,
                content,
                task,
            };
            store_learning_graph_with_conn(conn, &seed_record(&learning), |_| Ok(()))?;
        }
        conn.query("COMMIT")?;
        Ok(())
    })
}

/// With the buffer pool set far below the store's size, a stop and
/// `memory status` succeed with that pool. The read of memories at session
/// start and `memory compact` keep the engine's default pool and succeed too.
#[test]
fn with_a_pool_several_times_smaller_than_the_store_a_stop_status_and_compaction_succeed()
-> Result<()> {
    let env = GraphEnv::new();
    seed_long_tasks(&env.store)?;
    // SAFETY: edition 2024 requires unsafe; `GraphEnv` holds the env lock
    // and restores the variable on drop.
    unsafe { std::env::set_var(GRAPH_DB_BUFFER_POOL_ENV, SMALL_POOL_BYTES.to_string()) };

    let before = graph_store_status(&env.store)
        .context("status before the stop")?
        .context("store exists")?;
    let content = learning_text("stop", 0);
    let task = task_text("stop", 0);
    let learnings = AGENTS.map(|agent_id| SessionLearning {
        agent_id,
        content: &content,
        task: Some(&task),
        success: true,
    });
    let stored = store_session_learnings("small-pool-stop", &learnings).context("the stop")?;
    let recalled = open_runtime_backend(BackendChoice::GraphDb)?
        .load_prompt_context_memories("small-pool-stop")
        .context("the read of memories at session start")?;
    let after_stop = graph_store_status(&env.store)
        .context("status after the stop")?
        .context("store exists")?;
    let report = compact_graph_store(&env.store, &env.store.with_file_name("backup"))
        .context("compaction")?;
    let after_compact = graph_store_status(&env.store)
        .context("status after compaction")?
        .context("store exists")?;

    // The records need more than three times the pool.
    assert!(
        report.bytes_after > 3 * SMALL_POOL_BYTES,
        "compacted store {} bytes",
        report.bytes_after
    );
    for result in &stored {
        assert!(matches!(result, Ok(Some(_))), "{result:?}");
    }
    assert_eq!(recalled.len(), AGENTS.len());
    // The session node and one node per learning, each with one link.
    assert_eq!(after_stop.records, before.records + 1 + AGENTS.len() as u64);
    assert_eq!(
        after_stop.relationships,
        before.relationships + AGENTS.len() as u64
    );
    assert_eq!(
        (report.records, report.relationships),
        (after_stop.records, after_stop.relationships)
    );
    assert_eq!(
        (after_compact.records, after_compact.relationships),
        (after_stop.records, after_stop.relationships)
    );
    Ok(())
}

/// A buffer pool smaller than one 4 KiB page, which the engine refuses when
/// it opens a store, whatever the host.
const POOL_BELOW_ONE_PAGE: &str = "1024";

/// A stop and `memory status` give the engine the pool set in
/// `AMPLIHACK_GRAPH_DB_BUFFER_POOL_BYTES`, and fail with an error when it is
/// not a number of bytes or too small for the engine. A failed stop writes
/// nothing. The read of memories at session start keeps the engine's default
/// pool, so it succeeds whatever the setting holds. A value of 0 gives a stop
/// and `memory status` the engine's default pool.
#[test]
fn the_buffer_pool_setting_reaches_a_stop_and_status_and_no_other_open() -> Result<()> {
    fn stop_learnings<'a>(content: &'a str, task: &'a str) -> [SessionLearning<'a>; 2] {
        AGENTS.map(|agent_id| SessionLearning {
            agent_id,
            content,
            task: Some(task),
            success: true,
        })
    }
    let env = GraphEnv::new();
    let (first_content, first_task) = (learning_text("stop", 0), task_text("stop", 0));
    let (second_content, second_task) = (learning_text("stop", 1), task_text("stop", 1));
    let first = stop_learnings(&first_content, &first_task);
    let second = stop_learnings(&second_content, &second_task);
    store_session_learnings("session-before-the-setting", &first)?;
    let held = records(&env.store);
    let held_bytes = store_bytes(&env.store);

    for value in [POOL_BELOW_ONE_PAGE, "1GiB"] {
        // SAFETY: edition 2024 requires unsafe; `GraphEnv` holds the env lock
        // and restores the variable on drop.
        unsafe { std::env::set_var(GRAPH_DB_BUFFER_POOL_ENV, value) };

        let stop = store_session_learnings("session-with-the-setting", &second);
        let status = graph_store_status(&env.store);
        let recalled = open_runtime_backend(BackendChoice::GraphDb)?
            .load_prompt_context_memories("session-before-the-setting")
            .with_context(|| format!("the read at session start with {value:?}"))?;

        let stop_error = format!("{:#}", stop.err().context("the stop failed")?);
        let status_error = format!("{:#}", status.err().context("status failed")?);
        // A value that is not a number fails before the open, and the error
        // names the setting. The engine refuses a pool below one page.
        if value != POOL_BELOW_ONE_PAGE {
            assert!(
                stop_error.contains(GRAPH_DB_BUFFER_POOL_ENV),
                "{stop_error}"
            );
            assert!(
                status_error.contains(GRAPH_DB_BUFFER_POOL_ENV),
                "{status_error}"
            );
        }
        assert_eq!(recalled.len(), AGENTS.len(), "{value:?}");
        assert_eq!(store_bytes(&env.store), held_bytes, "{value:?}");
    }

    // SAFETY: as above.
    unsafe { std::env::set_var(GRAPH_DB_BUFFER_POOL_ENV, "0") };
    let stored = store_session_learnings("session-with-the-setting", &second)?;
    for result in &stored {
        assert!(matches!(result, Ok(Some(_))), "{result:?}");
    }
    // The session node and one node per learning.
    assert_eq!(records(&env.store), held + 1 + AGENTS.len() as u64);
    Ok(())
}
