//! `memory compact`: write the memory graph store again into a new file that
//! holds the same records, after keeping a copy of it.
//!
//! The engine does not reuse the space that rewritten or removed records
//! leave behind, so the file only grows (#3694). An export of the database
//! and an import into a fresh file give that space back. Compaction runs only
//! when the operator asks for it.

use super::backend::graph_db::{
    GraphDbConnection, GraphDbDatabase, GraphDbSystemConfig, resolve_memory_graph_db_path,
};
use super::store_status::{SIDECAR_SUFFIXES, count_graph, existing_sidecars, path_with_suffix};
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
/// 1. Open the store for writing, which takes its lock and fails while a
///    session holds it. Fold the write-ahead log into the main file, count
///    the nodes and relationships, and close it.
/// 2. Stop if any sidecar file still holds bytes.
/// 3. Copy the main file to `backup`, which must not exist, and check the
///    copy's size.
/// 4. Open the store read-only and keep it open until the swap, so no
///    writer gets in. Export it beside the store and import the export into a
///    fresh file. Stop unless the fresh file has the same counts.
/// 5. Stop if the store's size or modification time changed since step 1.
/// 6. Rename the fresh file over the store.
/// 7. Remove the export. The backup stays.
///
/// When `backup` exists, it fails before step 1 and the store is not opened.
/// On any failure before step 6 the temporary files are removed, the store
/// keeps its records and an error is returned. The backup is never removed.
pub fn compact_graph_store(store: &Path, backup: &Path) -> Result<CompactReport> {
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

    let result = compact_steps(store, backup, &export_dir, &fresh);
    if result.is_err() {
        for path in &temporaries {
            remove_path(path);
        }
    }
    result
}

fn compact_steps(
    store: &Path,
    backup: &Path,
    export_dir: &Path,
    fresh: &Path,
) -> Result<CompactReport> {
    // Step 1.
    let counts = {
        let db =
            GraphDbDatabase::new(store, GraphDbSystemConfig::default()).with_context(|| {
                format!(
                    "cannot open {} for writing; a session may be using it",
                    store.display()
                )
            })?;
        let conn = connect(&db)?;
        conn.query("CHECKPOINT")
            .context("cannot checkpoint the store")?;
        count_graph(&conn)?
    };
    let before = FileState::read(store)?;
    // The backup and the fresh file get the store's permissions.
    let permissions = fs::metadata(store)?.permissions();

    // Step 2.
    for (name, bytes) in existing_sidecars(store)? {
        if bytes > 0 {
            bail!(
                "{name} still holds {bytes} bytes after a checkpoint; the store is not compacted"
            );
        }
    }

    // Step 3.
    copy_to_new_file(store, backup, before.len, &permissions)?;

    // Step 4.
    let reader = GraphDbDatabase::new(store, GraphDbSystemConfig::default().read_only(true))
        .with_context(|| format!("cannot open {} read-only", store.display()))?;
    before.ensure_unchanged(store)?;
    connect(&reader)?
        .query(&format!("EXPORT DATABASE {}", cypher_path(export_dir)?))
        .context("cannot export the store")?;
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

    // Step 5.
    before.ensure_unchanged(store)?;
    remove_empty_sidecars(store)?;

    // Step 6.
    fs::rename(fresh, store)
        .with_context(|| format!("cannot rename {} over {}", fresh.display(), store.display()))?;
    drop(reader);

    // Step 7.
    if let Err(error) = fs::remove_dir_all(export_dir) {
        tracing::warn!(
            "compaction succeeded but {} was not removed: {error}",
            export_dir.display()
        );
    }

    Ok(CompactReport {
        store: store.to_path_buf(),
        backup: backup.to_path_buf(),
        bytes_before: before.len,
        bytes_after: fs::metadata(store)?.len(),
        records: counts.0,
        relationships: counts.1,
    })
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

/// Copy `from` to `to`, which must not exist, and give the copy
/// `permissions`. On failure, remove the partial copy and return an error.
fn copy_to_new_file(
    from: &Path,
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
        let mut source = fs::File::open(from)?;
        let copied = io::copy(&mut source, &mut target)?;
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
    let store = resolve_memory_graph_db_path()?;
    if fs::symlink_metadata(&store).is_err() {
        println!("path: {}", store.display());
        println!("store: absent");
        return Ok(());
    }
    let backup = default_backup_path(&store, chrono::Utc::now());
    let report = compact_graph_store(&store, &backup)?;
    for line in report.lines() {
        println!("{line}");
    }
    Ok(())
}
