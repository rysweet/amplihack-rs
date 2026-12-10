//! `memory status`: the size and the record count of the memory graph store.
//!
//! The store is one main file. The engine also keeps up to four sidecar files
//! beside it, named by a suffix on the main file's name. The status counts
//! the bytes of each one that exists, so an operator can tell growth in
//! records from growth in the files.
//!
//! The engine names the sidecar files after the path a session opened, not
//! after the file that path resolves to. When the store path is a symbolic
//! link, the status reads the file it points to and also counts the sidecar
//! files beside the link, which is where a session that opened the store
//! through the link keeps them.

use super::backend::graph_db::{
    GraphDbConnection, GraphDbDatabase, graph_i64, graph_rows, learning_graph_db_config,
    resolve_memory_graph_db_path,
};
use anyhow::{Context, Result, bail};
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Suffixes of the engine's sidecar files: `<store>.<suffix>`.
pub(crate) const SIDECAR_SUFFIXES: &[&str] = &["wal", "wal.checkpoint", "shadow", "tmp"];

/// What `memory status` reports for one store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphStoreStatus {
    pub path: PathBuf,
    pub main_bytes: u64,
    /// `(file name, bytes)` of each sidecar beside `path` that exists.
    pub sidecars: Vec<(String, u64)>,
    /// The symbolic link `path` was reached through, if any.
    pub link: Option<PathBuf>,
    /// `(file name, bytes)` of each sidecar beside `link` that exists.
    pub link_sidecars: Vec<(String, u64)>,
    /// Nodes across all node tables.
    pub records: u64,
    pub relationships: u64,
}

impl GraphStoreStatus {
    /// The main file and every sidecar, beside the file and beside the
    /// link, in bytes.
    pub fn total_bytes(&self) -> u64 {
        self.main_bytes
            + self
                .sidecars
                .iter()
                .chain(&self.link_sidecars)
                .map(|(_, bytes)| bytes)
                .sum::<u64>()
    }

    /// One `name: value` line per item.
    pub fn lines(&self) -> Vec<String> {
        let mut lines = vec![
            format!("path: {}", self.path.display()),
            format!("main file bytes: {}", self.main_bytes),
        ];
        for (name, bytes) in &self.sidecars {
            lines.push(format!("{name} bytes: {bytes}"));
        }
        if let Some(link) = &self.link {
            lines.push(format!("link: {}", link.display()));
            for (name, bytes) in &self.link_sidecars {
                lines.push(format!("link {name} bytes: {bytes}"));
            }
        }
        lines.push(format!("total bytes: {}", self.total_bytes()));
        lines.push(format!("records: {}", self.records));
        lines.push(format!("relationships: {}", self.relationships));
        lines
    }
}

/// `<store>.<suffix>`, beside the store.
pub(crate) fn path_with_suffix(store: &Path, suffix: &str) -> PathBuf {
    let mut name = OsString::from(store.as_os_str());
    name.push(".");
    name.push(suffix);
    PathBuf::from(name)
}

/// `(file name, bytes)` of each sidecar of `store` that exists.
pub(crate) fn existing_sidecars(store: &Path) -> Result<Vec<(String, u64)>> {
    let mut found = Vec::new();
    for suffix in SIDECAR_SUFFIXES {
        let path = path_with_suffix(store, suffix);
        match fs::symlink_metadata(&path) {
            Ok(meta) => {
                let name = path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default();
                found.push((name, meta.len()));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(error).with_context(|| format!("cannot read {}", path.display()));
            }
        }
    }
    Ok(found)
}

/// Nodes across all node tables, and relationships across all relationship
/// tables.
pub(crate) fn count_graph(conn: &GraphDbConnection<'_>) -> Result<(u64, u64)> {
    let count = |query: &str| -> Result<u64> {
        let rows = graph_rows(conn, query, vec![])?;
        let value = rows.first().map(|row| graph_i64(row.first())).transpose()?;
        Ok(value.unwrap_or(0).max(0) as u64)
    };
    Ok((
        count("MATCH (n) RETURN COUNT(n)")?,
        count("MATCH ()-[r]->() RETURN COUNT(r)")?,
    ))
}

/// The size and the counts of the store at `path`, read without writing.
///
/// `Ok(None)` when nothing is at `path`; no file or folder is created.
///
/// The engine (lbug 0.15.4) takes no lock when it opens a store read-only.
/// A session that has the store open for writing does not refuse this read,
/// and this read does not keep a session from writing. If a session writes
/// while it reads, the read may fail, or return counts from part-way through
/// that write.
pub fn graph_store_status(path: &Path) -> Result<Option<GraphStoreStatus>> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(error).with_context(|| format!("cannot read {}", path.display()));
        }
    };
    if !meta.is_file() {
        bail!("{} is not a single-file memory graph store", path.display());
    }

    let db = GraphDbDatabase::new(path, learning_graph_db_config()?.read_only(true)).with_context(
        || {
            format!(
                "cannot open the memory graph store {} read-only",
                path.display()
            )
        },
    )?;
    let (records, relationships) = {
        let conn =
            GraphDbConnection::new(&db).context("cannot connect to the memory graph store")?;
        count_graph(&conn)?
    };
    drop(db);

    Ok(Some(GraphStoreStatus {
        path: path.to_path_buf(),
        main_bytes: fs::metadata(path)?.len(),
        sidecars: existing_sidecars(path)?,
        link: None,
        link_sidecars: Vec::new(),
        records,
        relationships,
    }))
}

/// The store file the commands work on, for the store path `path`.
///
/// `Ok(None)` when nothing is at `path`. A path that is not a symbolic link
/// comes back unchanged. A symbolic link is resolved once, through any chain
/// of links, and the resolved path comes back when it names a regular file.
/// A broken link, or a link to anything other than a regular file, is an
/// error naming the path. Nothing is created or changed.
pub(crate) fn resolve_store_link(path: &Path) -> Result<Option<PathBuf>> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(error).with_context(|| format!("cannot read {}", path.display()));
        }
    };
    if !meta.file_type().is_symlink() {
        return Ok(Some(path.to_path_buf()));
    }
    let target = fs::canonicalize(path).map_err(|error| {
        anyhow::anyhow!(
            "{} is a symbolic link whose target cannot be reached: {error}",
            path.display()
        )
    })?;
    let target_meta = fs::symlink_metadata(&target).with_context(|| {
        format!(
            "cannot read {}, the target of {}",
            target.display(),
            path.display()
        )
    })?;
    if !target_meta.is_file() {
        bail!(
            "{} is a symbolic link to {}, which is not a single-file memory graph store",
            path.display(),
            target.display()
        );
    }
    Ok(Some(target))
}

/// `amplihack memory status`.
pub fn run_status() -> Result<()> {
    let path = resolve_memory_graph_db_path()?;
    let status = match resolve_store_link(&path)? {
        Some(store) if store != path => graph_store_status(&store)?
            .map(|status| -> Result<GraphStoreStatus> {
                Ok(GraphStoreStatus {
                    link_sidecars: existing_sidecars(&path)?,
                    link: Some(path.clone()),
                    ..status
                })
            })
            .transpose()?,
        Some(store) => graph_store_status(&store)?,
        None => None,
    };
    match status {
        Some(status) => {
            for line in status.lines() {
                println!("{line}");
            }
        }
        None => {
            println!("path: {}", path.display());
            println!("store: absent");
        }
    }
    Ok(())
}

#[cfg(all(test, unix))]
mod resolve_store_link_tests {
    use super::resolve_store_link;
    use std::fs;
    use std::os::unix::fs::symlink;

    #[test]
    fn absent_path_is_none() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("memory_graph.db");
        assert_eq!(resolve_store_link(&path).unwrap(), None);
    }

    #[test]
    fn plain_file_comes_back_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("memory_graph.db");
        fs::write(&path, b"x").unwrap();
        assert_eq!(resolve_store_link(&path).unwrap(), Some(path));
    }

    #[test]
    fn link_to_a_file_resolves_to_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target.db");
        fs::write(&target, b"x").unwrap();
        let first = dir.path().join("first");
        let link = dir.path().join("memory_graph.db");
        symlink(&target, &first).unwrap();
        symlink(&first, &link).unwrap();
        assert_eq!(
            resolve_store_link(&link).unwrap(),
            Some(fs::canonicalize(&target).unwrap())
        );
    }

    #[test]
    fn broken_link_is_an_error_naming_the_link() {
        let dir = tempfile::tempdir().unwrap();
        let link = dir.path().join("memory_graph.db");
        symlink(dir.path().join("missing.db"), &link).unwrap();
        let error = resolve_store_link(&link).unwrap_err().to_string();
        assert!(error.contains(&link.display().to_string()), "{error}");
    }

    #[test]
    fn link_to_a_folder_is_an_error_naming_the_link() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("folder");
        fs::create_dir(&folder).unwrap();
        let link = dir.path().join("memory_graph.db");
        symlink(&folder, &link).unwrap();
        let error = resolve_store_link(&link).unwrap_err().to_string();
        assert!(error.contains(&link.display().to_string()), "{error}");
    }
}
