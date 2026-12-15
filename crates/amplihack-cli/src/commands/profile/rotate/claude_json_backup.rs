//! Issue #3884: one backup a day of `~/.claude.json`, kept before a write
//! that adds an approved account move to the file, as
//! `<root>/.auto-switch.d/rotate/claude-json-backups/<YYYY-MM-DD>.json`.
//! The date is the UTC day of the write. The first backup of a day is kept
//! and never replaced: it is written and synced under [`PART`] in the same
//! folder, then moved to the dated name without replacing a file there, so
//! the dated name only ever holds a whole copy. Each time a new day's backup
//! is written, the folder
//! keeps the [`KEEP`] newest by date, the new one always among them, and
//! the older ones are removed. Only regular files named as a date are
//! counted or removed.
//!
//! Issue #3916: the approvals are written into each profile's config folder
//! too. Each profile's backups are kept the same way, in their own folder
//! `claude-json-backups/profiles/<name>/` ([`keep_for`]), so the first
//! folder written on a day does not take the day's name from the others.
//! `profile remove` removes that folder with the profile ([`remove_for`]),
//! since each backup holds the whole file, an API key included.

use super::super::super::ledger::RotateState;
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::{State, ensure_private_dir};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::store::{ProfileStore, rename_noreplace};
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

/// The folder under the rotate state that holds the backups.
pub const DIR: &str = "claude-json-backups";

/// The folder under [`DIR`] that holds one folder of backups per profile.
pub const PROFILES: &str = "profiles";

/// How many daily backups the folder keeps.
pub const KEEP: usize = 7;

/// The name a backup is written under before it takes its dated name. Not
/// a date, so [`prune`] never counts it. Both writers hold the state lock,
/// so one name serves; one left by a process killed mid-write is replaced
/// by the next backup.
pub const PART: &str = ".backup.part";

/// Keeps `bytes` as the backup for the UTC day of `at` in a private folder
/// under `rs`. The bytes go to a new private file, [`PART`], opened without
/// following a symlink and synced, which then takes the dated name without
/// replacing one. A backup already kept that day is left as it is, and that
/// is not an error. Any other failure is, and leaves no [`PART`] behind. A
/// new backup then removes the ones older than the [`KEEP`] newest.
#[cfg(test)]
pub fn keep(rs: &RotateState, bytes: &[u8], at: i64) -> io::Result<()> {
    keep_for(rs, None, bytes, at)
}

/// [`keep`] for the `.claude.json` of `profile`'s config folder, in
/// `claude-json-backups/profiles/<name>/`, or of `$HOME` for `None`.
pub fn keep_for(
    rs: &RotateState,
    profile: Option<&ProfileName>,
    bytes: &[u8],
    at: i64,
) -> io::Result<()> {
    rs.ensure().map_err(|e| io::Error::other(e.to_string()))?;
    let mut dir = rs.dir.join(DIR);
    ensure_private_dir(&dir)?;
    if let Some(name) = profile {
        dir = dir.join(PROFILES);
        ensure_private_dir(&dir)?;
        dir = dir.join(name.as_str());
        ensure_private_dir(&dir)?;
    }
    let day = chrono::DateTime::from_timestamp(at, 0)
        .ok_or_else(|| io::Error::other("the time is out of range"))?
        .format("%Y-%m-%d");
    let path = dir.join(format!("{day}.json"));
    if path.symlink_metadata().is_ok() {
        return Ok(());
    }
    let part = dir.join(PART);
    if let Err(e) = fs::remove_file(&part)
        && e.kind() != io::ErrorKind::NotFound
    {
        return Err(e);
    }
    if let Err(e) = write_part(&part, bytes) {
        let _ = fs::remove_file(&part);
        return Err(e);
    }
    match rename_noreplace(&part, &path) {
        Ok(()) => prune(&dir, &path),
        Err(e) => {
            let _ = fs::remove_file(&part);
            if e.kind() != io::ErrorKind::AlreadyExists {
                return Err(e);
            }
        }
    }
    Ok(())
}

/// Removes every backup of `profile`'s `.claude.json`, once the profile is
/// gone. The state lock is held meanwhile, as every writer of a backup holds
/// it, so a cycle that listed the profile before cannot leave one behind.
/// Nothing is done, or made, for a store with no state folder.
pub fn remove_for(store: &ProfileStore, profile: &ProfileName) -> Result<(), ProfileError> {
    let state = State::new(store.root())?;
    if !state.exists() {
        return Ok(());
    }
    let _lock = state.lock()?;
    let dir = RotateState::new(store.root()).dir.join(DIR).join(PROFILES);
    match fs::remove_dir_all(dir.join(profile.as_str())) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

/// Writes and syncs `bytes` to `part`, a new private file opened without
/// following a symlink.
fn write_part(part: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(part)?;
    file.write_all(bytes).and_then(|()| file.sync_all())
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
