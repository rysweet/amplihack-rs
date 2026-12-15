//! Issue #3884: one backup a day of `~/.claude.json`, kept before a write
//! that adds an approved account move to the file, as
//! `<root>/.auto-switch.d/rotate/claude-json-backups/<YYYY-MM-DD>.json`.
//! The date is the UTC day of the write. The first backup of a day is kept;
//! it is never replaced, and backups are never pruned.

use super::super::super::ledger::RotateState;
use crate::commands::profile::auto_switch::kit::ensure_private_dir;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;

/// The folder under the rotate state that holds the backups.
pub const DIR: &str = "claude-json-backups";

/// Keeps `bytes` as the backup for the UTC day of `at` in a private folder
/// under `rs`, in a new private file opened without following a symlink.
/// A backup already kept that day is left as it is, and that is not an
/// error. Any other failure is: a file left half written is removed.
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
    Ok(())
}
