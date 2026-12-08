use super::super::super::*;
use super::super::{MemoryRuntimeBackend, MemorySessionBackend, MemoryTreeBackend};
use super::learning::store_learning_graph_with_conn;
use super::queries::{
    collect_graph_db_agent_counts, delete_graph_session_with_conn, list_graph_sessions_from_conn,
    query_graph_memories_for_session,
};
use super::resolve::resolve_memory_graph_db_path;
use super::schema::init_graph_backend_schema;
use super::{GraphDbConnection, GraphDbDatabase, GraphDbSystemConfig};
use anyhow::{Context, Result};
use std::cell::Cell;
use std::path::Path;

pub(crate) struct GraphDbHandle {
    db: GraphDbDatabase,
}

impl GraphDbHandle {
    /// Open the memory graph store with the engine settings `config`.
    pub(crate) fn open_memory_db(config: GraphDbSystemConfig) -> Result<Self> {
        let path = resolve_memory_graph_db_path()?;
        Ok(Self {
            db: open_graph_db_with(&path, config)?,
        })
    }

    pub(crate) fn open_at_path(path: &Path) -> Result<Self> {
        Ok(Self {
            db: open_graph_db_at_path(path)?,
        })
    }

    pub(crate) fn with_conn<T>(
        &self,
        f: impl FnOnce(&GraphDbConnection<'_>) -> Result<T>,
    ) -> Result<T> {
        let conn = connect_graph_db(&self.db)?;
        f(&conn)
    }

    pub(crate) fn initialize(
        &self,
        init: impl FnOnce(&GraphDbConnection<'_>) -> Result<()>,
    ) -> Result<()> {
        self.with_conn(init)
    }

    pub(crate) fn with_initialized_conn<T>(
        &self,
        init: impl FnOnce(&GraphDbConnection<'_>) -> Result<()>,
        f: impl FnOnce(&GraphDbConnection<'_>) -> Result<T>,
    ) -> Result<T> {
        self.with_conn(|conn| {
            init(conn)?;
            f(conn)
        })
    }
}

pub(crate) struct GraphDbBackend {
    handle: GraphDbHandle,
    /// Whether this open has merged the store's free page ranges.
    free_pages_merged: Cell<bool>,
}

impl GraphDbBackend {
    /// Open the memory graph store with the engine's default buffer pool.
    pub(crate) fn open() -> Result<Self> {
        Self::open_with(GraphDbSystemConfig::default())
    }

    /// Open the memory graph store to store a session stop's learnings, with
    /// the buffer pool of `learning_graph_db_config`.
    pub(crate) fn open_for_learnings() -> Result<Self> {
        Self::open_with(learning_graph_db_config()?)
    }

    fn open_with(config: GraphDbSystemConfig) -> Result<Self> {
        let handle = GraphDbHandle::open_memory_db(config)?;
        let backend = Self {
            handle,
            free_pages_merged: Cell::new(false),
        };
        backend.handle.initialize(init_graph_backend_schema)?;
        Ok(backend)
    }

    fn with_conn<T>(&self, f: impl FnOnce(&GraphDbConnection<'_>) -> Result<T>) -> Result<T> {
        self.handle.with_conn(f)
    }

    /// Merge the free page ranges once, before this open first writes.
    fn merge_free_pages_before_first_write(&self, conn: &GraphDbConnection<'_>) -> Result<()> {
        if !self.free_pages_merged.get() {
            merge_free_pages(conn)?;
            self.free_pages_merged.set(true);
        }
        Ok(())
    }
}

/// Let the engine merge the store's free page ranges, so that the checkpoint
/// at close can write into the space that earlier checkpoints freed.
///
/// A checkpoint writes each column it rewrites to a new page range and frees
/// the old one. It saves the list of free ranges before it merges ranges that
/// lie side by side, and the merged list is lost when the process ends. The
/// next stop runs in a new process and finds only ranges too small for the
/// grown column, so the store grew at each stop by about the size of the
/// columns it rewrote (#3720). The engine also merges the list when a write
/// transaction rolls back, and the next checkpoint saves the merged list. An
/// empty write transaction, rolled back, does that.
///
/// It runs before the open writes anything, so each range it merges was
/// already free at the last checkpoint.
fn merge_free_pages(conn: &GraphDbConnection<'_>) -> Result<()> {
    conn.query("BEGIN TRANSACTION")
        .context("failed to begin the transaction that merges free pages")?;
    conn.query("ROLLBACK")
        .context("failed to roll back the transaction that merges free pages")?;
    Ok(())
}

impl MemoryTreeBackend for GraphDbBackend {
    fn backend_name(&self) -> &'static str {
        GRAPH_DB_TREE_BACKEND_NAME
    }

    fn load_session_rows(
        &self,
        session_id: Option<&str>,
        memory_type: Option<&str>,
    ) -> Result<Vec<(SessionSummary, Vec<MemoryRecord>)>> {
        self.with_conn(|conn| {
            let mut sessions = list_graph_sessions_from_conn(conn)?;
            if let Some(session_id) = session_id {
                sessions.retain(|session| session.session_id == session_id);
            }

            let mut session_rows = Vec::new();
            for session in sessions {
                let memories =
                    query_graph_memories_for_session(conn, &session.session_id, memory_type)?;
                let memory_count = memories.len();
                let mut session = session;
                session.memory_count = memory_count;
                session_rows.push((session, memories));
            }
            Ok(session_rows)
        })
    }

    fn collect_agent_counts(&self) -> Result<Vec<(String, usize)>> {
        self.with_conn(collect_graph_db_agent_counts)
    }
}

impl MemorySessionBackend for GraphDbBackend {
    fn list_sessions(&self) -> Result<Vec<SessionSummary>> {
        self.with_conn(list_graph_sessions_from_conn)
    }

    fn delete_session(&self, session_id: &str) -> Result<bool> {
        self.with_conn(|conn| delete_graph_session_with_conn(conn, session_id))
    }
}

impl MemoryRuntimeBackend for GraphDbBackend {
    fn load_prompt_context_memories(&self, session_id: &str) -> Result<Vec<MemoryRecord>> {
        self.with_conn(|conn| query_graph_memories_for_session(conn, session_id, None))
    }

    fn store_session_learning(&self, record: &SessionLearningRecord) -> Result<Option<String>> {
        self.with_conn(|conn| {
            store_learning_graph_with_conn(conn, record, |conn| {
                self.merge_free_pages_before_first_write(conn)
            })
        })
    }
}

/// Sets the engine's buffer pool, in bytes, when a session stop or
/// `memory status` opens the memory graph store.
pub(crate) const GRAPH_DB_BUFFER_POOL_ENV: &str = "AMPLIHACK_GRAPH_DB_BUFFER_POOL_BYTES";

/// The memory graph store's buffer pool when `GRAPH_DB_BUFFER_POOL_ENV` is
/// not set.
///
/// The engine's default pool is 80% of the machine's memory. At each open it
/// allocates a queue with one entry per 4 KiB of the pool, and it scans that
/// queue at each checkpoint and when a write transaction rolls back. On a
/// machine with 247 GB of memory, that took about 0.5 s of each session stop
/// (#3720). The store is far smaller than this pool; a page that does not fit
/// is read from the file again when it is needed.
const DEFAULT_GRAPH_DB_BUFFER_POOL_BYTES: u64 = 1 << 30;

/// The engine settings for the opens of the memory graph store by a session
/// stop and by `memory status`: the engine's defaults, with the buffer pool
/// from `AMPLIHACK_GRAPH_DB_BUFFER_POOL_BYTES`, or 1 GiB when it is not set.
/// A value of 0 keeps the engine's default pool.
///
/// These opens read only short values and counts, so the memory they need
/// does not grow with the long texts a store holds: stops and status reads
/// succeeded with a pool of 64 MiB on a store of 235 MB. Every other open
/// keeps the engine's default pool. The read of memories at session start,
/// `memory tree` and `memory clean` read whole memory nodes, and stores
/// written before the task was cut hold it in full; the read at session
/// start failed with that pool on that store. The export and import of
/// `memory compact` need memory that grows with the store.
pub(crate) fn learning_graph_db_config() -> Result<GraphDbSystemConfig> {
    let bytes = match std::env::var(GRAPH_DB_BUFFER_POOL_ENV) {
        Ok(value) if !value.trim().is_empty() => {
            value.trim().parse::<u64>().with_context(|| {
                format!("{GRAPH_DB_BUFFER_POOL_ENV} must be a number of bytes, not {value:?}")
            })?
        }
        _ => DEFAULT_GRAPH_DB_BUFFER_POOL_BYTES,
    };
    Ok(GraphDbSystemConfig::default().buffer_pool_size(bytes))
}

pub(crate) fn open_graph_db_at_path(path: &Path) -> Result<GraphDbDatabase> {
    open_graph_db_with(path, GraphDbSystemConfig::default())
}

fn open_graph_db_with(path: &Path, config: GraphDbSystemConfig) -> Result<GraphDbDatabase> {
    ensure_parent_dir(path)?;
    Ok(GraphDbDatabase::new(path, config)?)
}

pub(crate) fn connect_graph_db<'a>(db: &'a GraphDbDatabase) -> Result<GraphDbConnection<'a>> {
    GraphDbConnection::new(db).context("failed to connect to graph-backed memory DB")
}
