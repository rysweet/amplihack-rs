//! `memory compact`: write the memory graph store again into a new file that
//! holds the same records, after keeping a copy of it.
//!
//! The store's file never shrinks. Each session stop lets the engine merge
//! the space that earlier stops freed, so that the stop writes into it
//! (#3720), but the file keeps the size it has reached. A store that grew
//! before that change keeps the space it lost then. An export of the database
//! and an import into a fresh file give that space back. Compaction runs only
//! when the operator asks for it.
//!
//! Compaction opens the store with the engine's default buffer pool, not the
//! smaller pool of `learning_graph_db_config`. The export and the import need
//! memory that grows with the store. On a machine with 72 cores and a pool of
//! 1 GiB, the import of a store holding 210 MB failed.

use super::backend::graph_db::{
    GraphDbConnection, GraphDbDatabase, GraphDbSystemConfig, resolve_memory_graph_db_path,
};
use super::store_status::{
    SIDECAR_SUFFIXES, count_graph, existing_sidecars, path_with_suffix, resolve_store_link,
};
use anyhow::{Context, Result, bail};
use std::fs::{self, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// What one compaction did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompactReport {
    pub store: PathBuf,
    pub backup: PathBuf,
    pub bytes_before: u64,
    pub bytes_after: u64,
    /// Nodes across all node tables, the same before and after.
    pub records: u64,
    /// Relationships across all relationship tables, the same before and after.
    pub relationships: u64,
}

impl CompactReport {
    /// One `name: value` line per item.
    pub fn lines(&self) -> Vec<String> {
        vec![
            format!("path: {}", self.store.display()),
            format!("bytes before: {}", self.bytes_before),
            format!("bytes after: {}", self.bytes_after),
            format!("records: {}", self.records),
            format!("relationships: {}", self.relationships),
            format!("backup: {}", self.backup.display()),
        ]
    }
}

/// Compact the store at `store`, keeping a copy of it at `backup` first.
///
/// The steps, in order:
/// 1. Open the store for writing, which fails while a session has it open
///    for writing. Fold the write-ahead log into the main file and close it.
/// 2. Take the lock a session takes to write (see `StoreLock`) and hold it
///    to the end of step 7, so no session opens the store for writing
///    meanwhile. Stop if a session took it first, or if a sidecar file holds
///    bytes.
/// 3. Copy the main file to `backup`, which must not exist, through the
///    lock's descriptor, and check the copy's size.
/// 4. Open the backup read-only, count its nodes and relationships, export
///    it beside the store and import the export into a fresh file. Stop
///    unless the fresh file has the same counts.
/// 5. Stop if the store's size or modification time changed since step 2.
///    Remove the store's empty sidecar files.
/// 6. Rename the fresh file over the store.
/// 7. Remove the export and release the lock. The backup stays.
///
/// When `backup` exists, it fails before step 1 and the store is not opened.
/// On any failure before step 6 the temporary files are removed, the store
/// keeps its records and an error is returned. The backup is never removed.
pub fn compact_graph_store(store: &Path, backup: &Path) -> Result<CompactReport> {
    compact_graph_store_with(store, None, backup, &mut || Ok(()))
}

/// [`compact_graph_store`] for a store reached through the symbolic link
/// `link`, where `store` is the file the link resolves to.
///
/// The engine names its sidecar files after the path a session opened, so a
/// session that opened the store through the link keeps its write-ahead log
/// beside the link, not beside `store`. Compacting `store` would not fold
/// that log in, and the next session through the link would replay it
/// against the rebuilt file. The run therefore stops, naming each file and
/// its size, if a sidecar beside the link holds bytes: before the store is
/// opened, and again once the run holds the store's lock.
pub fn compact_graph_store_through_link(
    link: &Path,
    store: &Path,
    backup: &Path,
) -> Result<CompactReport> {
    compact_graph_store_with(store, Some(link), backup, &mut || Ok(()))
}

/// Stop if a sidecar file beside the link `link` holds bytes.
fn refuse_sidecars_beside_link(link: &Path) -> Result<()> {
    let held = existing_sidecars(link)?
        .into_iter()
        .filter(|(_, bytes)| *bytes > 0)
        .map(|(name, bytes)| format!("{name} holds {bytes} bytes"))
        .collect::<Vec<_>>();
    if !held.is_empty() {
        let dir = link
            .parent()
            .map(|dir| dir.display().to_string())
            .unwrap_or_default();
        bail!(
            "in {dir}, beside the link {}: {}. A session last used the store through the link and \
             left these files there, where compacting the file the link points to would not \
             fold them in. Open and close a session through the link so it folds them into the \
             store, then run again. Removing them instead discards the writes they hold. The \
             store is not compacted",
            link.display(),
            held.join(", ")
        );
    }
    Ok(())
}

/// [`compact_graph_store`], calling `while_locked` after the import and
/// before step 5, while the run holds the store's lock. An error from it
/// fails the run as a failure of step 4 does. Tests try a write there.
/// `link`, when given, is the symbolic link the store was reached through;
/// see [`compact_graph_store_through_link`].
pub(crate) fn compact_graph_store_with(
    store: &Path,
    link: Option<&Path>,
    backup: &Path,
    while_locked: &mut dyn FnMut() -> Result<()>,
) -> Result<CompactReport> {
    let meta = fs::symlink_metadata(store)
        .with_context(|| format!("no memory graph store at {}", store.display()))?;
    if !meta.is_file() {
        bail!(
            "{} is not a single-file memory graph store",
            store.display()
        );
    }

    // Checked before the store is opened, so a taken path leaves every byte
    // of the store as it was. The copy in step 3 checks again.
    if fs::symlink_metadata(backup).is_ok() {
        bail!(
            "{} exists; a backup is never written over",
            backup.display()
        );
    }

    // Checked before the store is opened: the step-1 checkpoint opens
    // `store`, which replays only the log beside `store`.
    if let Some(link) = link {
        refuse_sidecars_beside_link(link)?;
    }

    let export_dir = path_with_suffix(store, "compact-export");
    let fresh = path_with_suffix(store, "compact-new");
    let mut temporaries = vec![export_dir.clone(), fresh.clone()];
    temporaries.extend(
        SIDECAR_SUFFIXES
            .iter()
            .map(|suffix| path_with_suffix(&fresh, suffix)),
    );
    for path in &temporaries {
        if fs::symlink_metadata(path).is_ok() {
            bail!(
                "{} is left from an earlier compaction; remove it and run again",
                path.display()
            );
        }
    }

    let result = compact_steps(store, link, backup, &export_dir, &fresh, while_locked);
    if result.is_err() {
        for path in &temporaries {
            remove_path(path);
        }
    }
    result
}

fn compact_steps(
    store: &Path,
    link: Option<&Path>,
    backup: &Path,
    export_dir: &Path,
    fresh: &Path,
    while_locked: &mut dyn FnMut() -> Result<()>,
) -> Result<CompactReport> {
    // Step 1. The run takes its own lock only once this database has
    // closed: closing the engine's descriptor on the main file releases every
    // lock this process holds on that file, the run's own included.
    {
        let db =
            GraphDbDatabase::new(store, GraphDbSystemConfig::default()).with_context(|| {
                format!(
                    "cannot open {} for writing; a session may be using it",
                    store.display()
                )
            })?;
        connect(&db)?
            .query("CHECKPOINT")
            .context("cannot checkpoint the store")?;
    }

    // Step 2. A session that opened the store between step 1 and here has
    // either stopped, and its writes are in the files checked below and in
    // the copy, or still holds the lock, and taking it fails.
    let lock = StoreLock::take(store)?;
    for (name, bytes) in existing_sidecars(store)? {
        if bytes > 0 {
            bail!(
                "{name} still holds {bytes} bytes after a checkpoint; the store is not compacted"
            );
        }
    }
    // A session through the link may have stopped uncleanly since the
    // check before step 1. The lock follows the file, not the path, so no
    // session writes beside the link from here on.
    if let Some(link) = link {
        refuse_sidecars_beside_link(link)?;
    }
    let before = FileState::read(store)?;
    // The backup and the fresh file get the store's permissions.
    let permissions = fs::metadata(store)?.permissions();

    // Step 3.
    copy_to_new_file(&lock.file, backup, before.len, &permissions)?;

    // Step 4. The export reads the backup, not the store: the engine would
    // open the store through a descriptor of its own, and closing that
    // descriptor would release the lock.
    let counts = {
        let reader = GraphDbDatabase::new(backup, GraphDbSystemConfig::default().read_only(true))
            .with_context(|| {
            format!("cannot open the backup {} read-only", backup.display())
        })?;
        let conn = connect(&reader)?;
        let counts = count_graph(&conn)?;
        conn.query(&format!("EXPORT DATABASE {}", cypher_path(export_dir)?))
            .context("cannot export the backup")?;
        counts
    };
    let fresh_counts = {
        let db = GraphDbDatabase::new(fresh, GraphDbSystemConfig::default())
            .with_context(|| format!("cannot create {}", fresh.display()))?;
        let conn = connect(&db)?;
        conn.query(&format!("IMPORT DATABASE {}", cypher_path(export_dir)?))
            .context("cannot import the export into a fresh store")?;
        count_graph(&conn)?
    };
    if fresh_counts != counts {
        bail!(
            "the fresh store holds {} records and {} relationships, the store {} and {}; the store is not compacted",
            fresh_counts.0,
            fresh_counts.1,
            counts.0,
            counts.1
        );
    }
    remove_empty_sidecars(fresh)?;
    fs::set_permissions(fresh, permissions)
        .with_context(|| format!("cannot set the permissions of {}", fresh.display()))?;
    while_locked()?;

    // Step 5. No session holds the store for writing, so an empty sidecar is
    // not in use.
    before.ensure_unchanged(store)?;
    remove_empty_sidecars(store)?;

    // Step 6.
    fs::rename(fresh, store)
        .with_context(|| format!("cannot rename {} over {}", fresh.display(), store.display()))?;

    // Step 7. The lock is on the replaced file, which no new open reaches.
    // It is held to here because the engine opens a file and then locks it:
    // a session that opened the replaced file just before the rename fails
    // to lock it while the lock is held.
    if let Err(error) = fs::remove_dir_all(export_dir) {
        tracing::warn!(
            "compaction succeeded but {} was not removed: {error}",
            export_dir.display()
        );
    }
    let bytes_after = fs::metadata(store)?.len();
    drop(lock);

    Ok(CompactReport {
        store: store.to_path_buf(),
        backup: backup.to_path_buf(),
        bytes_before: before.len,
        bytes_after,
        records: counts.0,
        relationships: counts.1,
    })
}

/// A write lock over the whole main file, held through a descriptor of the
/// run's own. It is the lock the engine takes when it opens a store for
/// writing, an `fcntl` record lock of type `F_WRLCK` over the whole file, so
/// a session's open for writing fails while it is held.
///
/// The engine takes no lock when it opens a store read-only, so a read-only
/// open keeps no writer out. A record lock belongs to the process and the
/// file: closing any descriptor this process holds on the main file releases
/// it. While it is held, the run opens the main file through no other
/// descriptor.
struct StoreLock {
    file: fs::File,
}

impl StoreLock {
    #[cfg(unix)]
    fn take(store: &Path) -> Result<Self> {
        use std::os::fd::AsRawFd;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(store)
            .with_context(|| format!("cannot open {}", store.display()))?;
        // SAFETY: `flock` is a plain C struct, for which all zeroes is a
        // valid value.
        let mut lock: libc::flock = unsafe { std::mem::zeroed() };
        lock.l_type = libc::F_WRLCK as _;
        lock.l_whence = libc::SEEK_SET as _;
        // `l_start` and `l_len` stay 0: from the first byte to the end of
        // the file, however long it grows, as the engine locks it.
        // SAFETY: the descriptor is open for the whole call, and `lock` is a
        // valid `flock` that outlives it.
        if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_SETLK, &lock) } == -1 {
            return Err(io::Error::last_os_error()).with_context(|| {
                format!(
                    "cannot lock {}; a session opened it for writing after the checkpoint, so run again once it has stopped",
                    store.display()
                )
            });
        }
        Ok(Self { file })
    }

    #[cfg(not(unix))]
    fn take(_store: &Path) -> Result<Self> {
        bail!("memory compact runs only on Linux and macOS, where it can take the store's lock")
    }
}

fn connect(db: &GraphDbDatabase) -> Result<GraphDbConnection<'_>> {
    GraphDbConnection::new(db).context("cannot connect to the memory graph store")
}

/// The size and modification time of the main file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileState {
    len: u64,
    modified: SystemTime,
}

impl FileState {
    fn read(path: &Path) -> Result<Self> {
        let meta = fs::metadata(path).with_context(|| format!("cannot read {}", path.display()))?;
        Ok(Self {
            len: meta.len(),
            modified: meta.modified()?,
        })
    }

    fn ensure_unchanged(&self, path: &Path) -> Result<()> {
        if Self::read(path)? != *self {
            bail!(
                "{} changed during compaction; the store is not compacted",
                path.display()
            );
        }
        Ok(())
    }
}

/// Copy `from`, from its first byte, to `to`, which must not exist, and give
/// the copy `permissions`. On failure, remove the partial copy and return an
/// error.
fn copy_to_new_file(
    mut from: &fs::File,
    to: &Path,
    expected_len: u64,
    permissions: &fs::Permissions,
) -> Result<()> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    // Private until the store's own permissions are set below.
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut target = options
        .open(to)
        .with_context(|| format!("cannot create the backup {}", to.display()))?;
    let copied = (|| -> Result<()> {
        let copied = io::copy(&mut from, &mut target)?;
        target.set_permissions(permissions.clone())?;
        target.sync_all()?;
        if copied != expected_len || fs::metadata(to)?.len() != expected_len {
            bail!("the backup has {copied} bytes, the store {expected_len}");
        }
        Ok(())
    })();
    if let Err(error) = copied {
        drop(target);
        remove_path(to);
        return Err(error.context(format!("cannot copy the store to {}", to.display())));
    }
    Ok(())
}

/// Remove the empty sidecars of `store`; fail on one that holds bytes.
fn remove_empty_sidecars(store: &Path) -> Result<()> {
    for (name, bytes) in existing_sidecars(store)? {
        if bytes > 0 {
            bail!("{name} holds {bytes} bytes; the store is not compacted");
        }
        let path = store.with_file_name(&name);
        fs::remove_file(&path).with_context(|| format!("cannot remove {}", path.display()))?;
    }
    Ok(())
}

fn remove_path(path: &Path) {
    let removed = match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(_) => return,
    };
    if let Err(error) = removed {
        tracing::warn!("cannot remove {}: {error}", path.display());
    }
}

/// `path` as a quoted Cypher string.
fn cypher_path(path: &Path) -> Result<String> {
    let text = path
        .to_str()
        .with_context(|| format!("{} is not valid UTF-8", path.display()))?;
    if text.contains(['\'', '\\']) {
        bail!(
            "{} holds a quote or a backslash, which the export statement cannot take",
            path.display()
        );
    }
    Ok(format!("'{text}'"))
}

/// `<store file name>.backup-<UTC time>`, beside the store.
pub fn default_backup_path(store: &Path, now: chrono::DateTime<chrono::Utc>) -> PathBuf {
    path_with_suffix(store, &format!("backup-{}", now.format("%Y%m%dT%H%M%SZ")))
}

/// `amplihack memory compact`.
pub fn run_compact() -> Result<()> {
    let path = resolve_memory_graph_db_path()?;
    // A store reached through a symbolic link is compacted where the link
    // points: the backup and the temporary files go beside the target, and
    // the link is left as it is. Sessions open the store through the link,
    // so its sidecar files sit beside the link, and those are checked too.
    let Some(store) = resolve_store_link(&path)? else {
        println!("path: {}", path.display());
        println!("store: absent");
        return Ok(());
    };
    let backup = default_backup_path(&store, chrono::Utc::now());
    let report = if store == path {
        compact_graph_store(&store, &backup)?
    } else {
        compact_graph_store_through_link(&path, &store, &backup)?
    };
    for line in report.lines() {
        println!("{line}");
    }
    Ok(())
}
