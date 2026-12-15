//! Issues #3884 and #3916: the write of approved account moves into the
//! `.claude.json` of one Claude config folder, shared by the rotator's move
//! into `$HOME` (`swap_finish::finish`) and the write into every folder
//! ([`write_folder`], called by `account_moves_sync.rs`).
//!
//! Each write runs in this order, for each folder on its own:
//! 1. the file is read and, when it lacks a pair, the folder's backup for
//!    the day is kept ([`back_up`], [`claude_json_backup::keep_for`]);
//! 2. the file is read again;
//! 3. [`merge`] adds the missing pairs to what that read found;
//! 4. outside the rotator's move, the file's inode, size and modification
//!    time are compared with those of that read, and a file that changed is
//!    left for this time ([`Skip::Changed`]);
//! 5. the file is replaced atomically.
//!
//! The backup's write and sync come before the read the merge uses, so a
//! write by another process that lands after the backup is kept. One that
//! lands after the comparison and before the replace is lost: the replace
//! puts back what was read, with the pairs added, and no later write here
//! restores what the other process wrote. That window holds the write and
//! sync of the new copy, and the rename. The rotator's move compares
//! nothing, because it has to put the incoming `oauthAccount` in place, so
//! its window starts at the read.

use super::super::super::ledger::RotateState;
use super::{Counts, Folder, Refusal, Skip, add_pairs, claude_json_backup, missing, skipped};
use crate::commands::profile::auto_switch::kit::{
    CLAUDE_JSON, MAX_CLAUDE_JSON, euid, read_bounded_nofollow, same_version, writable_by_others,
    write_atomic_keep_mode,
};
use crate::commands::profile::name::ProfileName;
use serde_json::Value;
use std::fs::{self, Metadata};
use std::os::unix::fs::MetadataExt;
use std::path::Path;

/// `~/.claude.json` as read for one write.
pub enum HomeJson {
    Missing,
    /// Not a regular file of at most `MAX_CLAUDE_JSON` bytes holding a
    /// JSON object, or not readable.
    Unreadable,
    /// The bytes read and the object parsed from them.
    Found(Vec<u8>, Value),
}

/// Reads `home`'s `.claude.json` for one write: bounded, never through a
/// symlink.
pub fn read_home(home: &Path) -> HomeJson {
    match read_bounded_nofollow(&home.join(CLAUDE_JSON), MAX_CLAUDE_JSON) {
        Ok(None) => HomeJson::Missing,
        Ok(Some((raw, _))) => match serde_json::from_slice::<Value>(&raw) {
            Ok(v) if v.is_object() => HomeJson::Found(raw, v),
            _ => HomeJson::Unreadable,
        },
        Err(_) => HomeJson::Unreadable,
    }
}

/// One folder's `.claude.json` as [`write_folder`] reads it.
struct Read {
    raw: Vec<u8>,
    meta: Metadata,
    v: Value,
}

/// Reads `dir`'s `.claude.json` as [`read_home`] does, and only from a
/// regular file of the current user that others cannot write: the rule
/// `identify.rs` applies to the same files. `None` for a missing file.
fn read_checked(dir: &Path) -> Result<Option<Read>, Skip> {
    let found = read_bounded_nofollow(&dir.join(CLAUDE_JSON), MAX_CLAUDE_JSON);
    let Some((raw, meta)) = found.map_err(|_| Skip::Home)? else {
        return Ok(None);
    };
    if meta.uid() != euid() || writable_by_others(&meta) {
        return Err(Skip::Unsafe);
    }
    match serde_json::from_slice::<Value>(&raw) {
        Ok(v) if v.is_object() => Ok(Some(Read { raw, meta, v })),
        _ => Err(Skip::Home),
    }
}

/// Issue #3916: the accounts `folder`'s `.claude.json` names
/// ([`super::config_keys`]). None for a file that is missing or that
/// [`write_folder`] would refuse.
pub fn config_keys_in(folder: &Folder) -> Vec<String> {
    match read_checked(folder.dir()) {
        Ok(Some(read)) => super::config_keys(&read.v),
        _ => Vec::new(),
    }
}

/// Keeps `raw` as the backup for the UTC day of `at` of the folder of
/// `profile`, or of `$HOME`.
fn keep(
    rs: &RotateState,
    profile: Option<&ProfileName>,
    raw: &[u8],
    at: i64,
) -> Result<(), Refusal> {
    claude_json_backup::keep_for(rs, profile, raw, at).map_err(|e| Refusal::with(Skip::Backup, e))
}

/// Step 1 of the rotator's move: when `home`'s `.claude.json`, read now,
/// lacks a pair among `keys`, keeps its bytes as the backup for the UTC day
/// of `at`. `false` only when that backup was due and could not be kept,
/// with one warning and one rotate log line: the write then adds no pair. A
/// missing or unreadable file is left to the read that follows.
pub fn back_up(rs: &RotateState, home: &Path, keys: &[String], at: i64) -> bool {
    let kept = match read_home(home) {
        HomeJson::Found(raw, v) if missing(&v, keys).is_some_and(|m| !m.pairs.is_empty()) => {
            keep(rs, None, &raw, at)
        }
        _ => Ok(()),
    };
    kept.map_err(|r| skipped(rs, None, &r)).is_ok()
}

/// Step 3 of the rotator's move: [`merge_in`] for `$HOME`. `None`, with one
/// warning and one rotate log line, when it is refused.
pub fn merge(
    rs: &RotateState,
    v: &mut Value,
    raw: Option<&[u8]>,
    keys: &[String],
    at: i64,
) -> Option<Counts> {
    merge_in(rs, None, v, raw, keys, at)
        .map_err(|r| skipped(rs, None, &r))
        .ok()
}

/// Step 3: merges the pairs among `keys` into `v`, read from `raw` (`None`
/// for a file that did not exist), in the folder of `profile` or `$HOME`. A
/// pair missing from an existing file needs the folder's backup for the UTC
/// day of `at`: step 1 has normally kept it, and a backup already kept that
/// day is not written again, so only a pair that went missing between the
/// two reads makes the backup here. Refused, with `v` unchanged, when its
/// [`super::APPROVED_MOVES`] value is not an object or the backup failed.
fn merge_in(
    rs: &RotateState,
    profile: Option<&ProfileName>,
    v: &mut Value,
    raw: Option<&[u8]>,
    keys: &[String],
    at: i64,
) -> Result<Counts, Refusal> {
    let m = missing(v, keys).ok_or(Skip::Moves)?;
    if let Some(raw) = raw.filter(|_| !m.pairs.is_empty()) {
        keep(rs, profile, raw, at)?;
    }
    add_pairs(v, keys).ok_or_else(|| Skip::Moves.into())
}

/// Issue #3916: adds to the `.claude.json` of `folder` every ordered pair
/// among `keys` that it lacks, in the order the module names, and returns
/// the counts. Nothing is written, and none is added, when the file is
/// missing (Claude Code makes it at first launch, and a later write fills
/// it) or no pair is missing. A file that is a symlink, too large, not a
/// JSON object, not the user's own or writable by others, an approvals
/// value that is not an object, a backup that cannot be kept, a file another
/// process changed after the second read and a write that fails are each
/// refused, and write nothing. The caller holds the state lock.
pub fn write_folder(
    rs: &RotateState,
    folder: &Folder,
    keys: &[String],
    at: i64,
) -> Result<Counts, Refusal> {
    let (dir, profile) = (folder.dir(), folder.profile());
    let Some(first) = read_checked(dir)? else {
        return Ok(Counts::default());
    };
    let m = missing(&first.v, keys).ok_or(Skip::Moves)?;
    if m.pairs.is_empty() {
        return Ok(Counts {
            added: 0,
            present: m.present,
        });
    }
    keep(rs, profile, &first.raw, at)?;
    before_reread(dir);
    let Some(Read { raw, meta, mut v }) = read_checked(dir)? else {
        return Ok(Counts::default());
    };
    let counts = merge_in(rs, profile, &mut v, Some(&raw), keys, at)?;
    if counts.added == 0 {
        return Ok(counts);
    }
    let failed = |e| Refusal::with(Skip::Write, e);
    let bytes = serde_json::to_vec_pretty(&v).map_err(|e| failed(e.into()))?;
    before_replace(dir);
    let same =
        fs::symlink_metadata(dir.join(CLAUDE_JSON)).is_ok_and(|now| same_version(&meta, &now));
    if !same {
        return Err(Skip::Changed.into());
    }
    write_atomic_keep_mode(dir, CLAUDE_JSON, &bytes).map_err(failed)?;
    Ok(counts)
}

#[cfg(test)]
thread_local! {
    /// Run on both paths after the backup ([`back_up`]) and just before
    /// a folder's `.claude.json` is read again for the write, with the folder. Unset
    /// outside the test that sets it.
    pub(in crate::commands::profile) static BEFORE_REREAD:
        std::cell::Cell<Option<fn(&Path)>> = const { std::cell::Cell::new(None) };
    /// Run by [`write_folder`] after the merge and before it compares the
    /// file with what it read, with the folder. Unset as above.
    pub(in crate::commands::profile) static BEFORE_REPLACE:
        std::cell::Cell<Option<fn(&Path)>> = const { std::cell::Cell::new(None) };
}

/// Runs [`BEFORE_REPLACE`] when a test set it; nothing otherwise.
fn before_replace(dir: &Path) {
    #[cfg(test)]
    if let Some(f) = BEFORE_REPLACE.with(std::cell::Cell::get) {
        f(dir);
    }
    #[cfg(not(test))]
    let _ = dir;
}

/// Runs [`BEFORE_REREAD`] when a test set it; nothing otherwise.
pub fn before_reread(home: &Path) {
    #[cfg(test)]
    if let Some(f) = BEFORE_REREAD.with(std::cell::Cell::get) {
        f(home);
    }
    #[cfg(not(test))]
    let _ = home;
}
