//! Issue #3884: one backup a day of `~/.claude.json`, kept before a write
//! that adds an approved account move to the file, as
//! `<root>/.auto-switch.d/rotate/claude-json-backups/<YYYY-MM-DD>.json`.
//! The date is the UTC day of the write. The first backup of a day is kept
//! and never replaced. Each time a new day's backup is written, the folder
//! keeps the [`KEEP`] newest by date, the new one always among them, and
//! the older ones are removed. Only regular files named as a date are
//! counted or removed.

use super::super::super::ledger::RotateState;
use crate::commands::profile::auto_switch::kit::ensure_private_dir;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

/// The folder under the rotate state that holds the backups.
pub const DIR: &str = "claude-json-backups";

/// How many daily backups the folder keeps.
pub const KEEP: usize = 7;

/// Keeps `bytes` as the backup for the UTC day of `at` in a private folder
/// under `rs`, in a new private file opened without following a symlink.
/// A backup already kept that day is left as it is, and that is not an
/// error. Any other failure is: a file left half written is removed. A
/// new backup then removes the ones older than the [`KEEP`] newest.
pub fn keep(rs: &RotateState, bytes: &[u8], at: i64) -> io::Result<()> {
    rs.ensure().map_err(|e| io::Error::other(e.to_string()))?;
    let dir = rs.dir.join(DIR);
    ensure_private_dir(&dir)?;
    let day = chrono::DateTime::from_timestamp(at, 0)
        .ok_or_else(|| io::Error::other("the time is out of range"))?
        .format("%Y-%m-%d");
    let path = dir.join(format!("{day}.json"));
    let opened = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(&path);
    let mut file = match opened {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => return Ok(()),
        Err(e) => return Err(e),
    };
    if let Err(e) = file.write_all(bytes).and_then(|()| file.sync_all()) {
        drop(file);
        let _ = fs::remove_file(&path);
        return Err(e);
    }
    prune(&dir, &path);
    Ok(())
}

/// Whether `name` is `<YYYY-MM-DD>.json` for a real date.
fn dated(name: &str) -> bool {
    name.strip_suffix(".json")
        .is_some_and(|d| d.len() == 10 && chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").is_ok())
}

/// Removes the dated backups in `dir` older than the [`KEEP`] newest,
/// counting `new`, which is never removed. A folder that cannot be listed
/// or a backup that cannot be removed is one warning; the backup just
/// written stands either way.
fn prune(dir: &Path, new: &Path) {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) => return eprintln!("warning: old ~/.claude.json backups were not listed: {e}"),
    };
    let mut older: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_str().is_some_and(dated))
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| e.path())
        .filter(|p| p != new)
        .collect();
    older.sort();
    let surplus = older.len().saturating_sub(KEEP - 1);
    for path in &older[..surplus] {
        if let Err(e) = fs::remove_file(path) {
            eprintln!("warning: an old ~/.claude.json backup was not removed: {e}");
        }
    }
}
