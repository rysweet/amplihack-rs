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
//! 4. the file is replaced atomically.
//!
//! The backup's write and sync come before the read the merge uses, so a
//! write by another process that lands after the backup is kept. One that
//! lands between that read and the replace is lost: the replace puts back
//! what was read, with the pairs added. That window holds the merge, the
//! write and sync of the new copy, and the rename. A pair lost that way is
//! added again by the next write.

use super::super::super::daemon;
use super::super::super::ledger::RotateState;
use super::{
    Counts, Folder, Skip, add_pairs, claude_json_backup, count_line_in, missing, skip_line_in,
    skipped_in,
};
use crate::commands::profile::auto_switch::kit::{
    CLAUDE_JSON, MAX_CLAUDE_JSON, euid, read_bounded_nofollow, writable_by_others,
    write_atomic_keep_mode,
};
use crate::commands::profile::name::ProfileName;
use serde_json::Value;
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
enum Checked {
    Missing,
    Found(Vec<u8>, Value),
    /// Why the folder is skipped.
    Refused(Skip),
}

/// Reads `dir`'s `.claude.json` as [`read_home`] does, and only from a
/// regular file of the current user that others cannot write: the rule
/// `identify.rs` applies to the same files.
fn read_checked(dir: &Path) -> Checked {
    let (raw, meta) = match read_bounded_nofollow(&dir.join(CLAUDE_JSON), MAX_CLAUDE_JSON) {
        Ok(None) => return Checked::Missing,
        Ok(Some(found)) => found,
        Err(_) => return Checked::Refused(Skip::Home),
    };
    if meta.uid() != euid() || writable_by_others(&meta) {
        return Checked::Refused(Skip::Unsafe);
    }
    match serde_json::from_slice::<Value>(&raw) {
        Ok(v) if v.is_object() => Checked::Found(raw, v),
        _ => Checked::Refused(Skip::Home),
    }
}

/// Issue #3916: the accounts `folder`'s `.claude.json` names
/// ([`super::config_keys`]). None for a file that is missing or that
/// [`write_folder`] would refuse.
pub fn config_keys_in(folder: &Folder) -> Vec<String> {
    match read_checked(folder.dir()) {
        Checked::Found(_, v) => super::config_keys(&v),
        _ => Vec::new(),
    }
}

/// Keeps `raw` as the backup for the UTC day of `at` of the folder of
/// `profile`, or of `$HOME`. `false` when it could not be kept: one warning
/// with the error, and one rotate log line.
fn keep_or_skip(rs: &RotateState, profile: Option<&ProfileName>, raw: &[u8], at: i64) -> bool {
    let Err(e) = claude_json_backup::keep_for(rs, profile, raw, at) else {
        return true;
    };
    let line = skip_line_in(profile, Skip::Backup);
    eprintln!("warning: {line} ({e})");
    daemon::log_line(rs, &line);
    false
}

/// Step 1 of the rotator's move: when `home`'s `.claude.json`, read now,
/// lacks a pair among `keys`, keeps its bytes as the backup for the UTC day
/// of `at`. `false` only when that backup was due and could not be kept:
/// the write then adds no pair. A missing or unreadable file is left to the
/// read that follows.
pub fn back_up(rs: &RotateState, home: &Path, keys: &[String], at: i64) -> bool {
    match read_home(home) {
        HomeJson::Found(raw, v) if missing(&v, keys).is_some_and(|m| !m.pairs.is_empty()) => {
            keep_or_skip(rs, None, &raw, at)
        }
        _ => true,
    }
}

/// Step 3 for `$HOME`: [`merge_in`] with no profile.
pub fn merge(
    rs: &RotateState,
    v: &mut Value,
    raw: Option<&[u8]>,
    keys: &[String],
    at: i64,
) -> Option<Counts> {
    merge_in(rs, None, v, raw, keys, at)
}

/// Step 3: merges the pairs among `keys` into `v`, read from `raw` (`None`
/// for a file that did not exist), in the folder of `profile` or `$HOME`. A
/// pair missing from an existing file needs the folder's backup for the UTC
/// day of `at`: step 1 has normally kept it, and a backup already kept that
/// day is not written again, so only a pair that went missing between the
/// two reads makes the backup here. `None`, with `v` unchanged, when its
/// [`super::APPROVED_MOVES`] value is not an object or the backup failed;
/// each is one warning and one rotate log line.
fn merge_in(
    rs: &RotateState,
    profile: Option<&ProfileName>,
    v: &mut Value,
    raw: Option<&[u8]>,
    keys: &[String],
    at: i64,
) -> Option<Counts> {
    let Some(m) = missing(v, keys) else {
        skipped_in(rs, profile, Skip::Moves);
        return None;
    };
    if let Some(raw) = raw.filter(|_| !m.pairs.is_empty())
        && !keep_or_skip(rs, profile, raw, at)
    {
        return None;
    }
    add_pairs(v, keys)
}

/// Issue #3916: adds to the `.claude.json` of `folder` every ordered pair
/// among `keys` that it lacks, in the order the module names, and logs one
/// line of counts naming the folder. Nothing is written or logged when the
/// file is missing (Claude Code makes it at first launch, and a later write
/// fills it) or no pair is missing. A file that is a symlink, too large, not
/// a JSON object, not the user's own or writable by others, an approvals
/// value that is not an object, a backup that cannot be kept and a write
/// that fails are each one warning and one rotate log line, and write
/// nothing. The caller holds the state lock.
pub fn write_folder(rs: &RotateState, folder: &Folder, keys: &[String], at: i64) {
    let (dir, profile) = (folder.dir(), folder.profile());
    let read = |rs: &RotateState| match read_checked(dir) {
        Checked::Found(raw, v) => Some((raw, v)),
        Checked::Missing => None,
        Checked::Refused(s) => {
            skipped_in(rs, profile, s);
            None
        }
    };
    let Some((raw, v)) = read(rs) else {
        return;
    };
    match missing(&v, keys) {
        None => return skipped_in(rs, profile, Skip::Moves),
        Some(m) if m.pairs.is_empty() => return,
        Some(_) if !keep_or_skip(rs, profile, &raw, at) => return,
        Some(_) => {}
    }
    before_reread(dir);
    let Some((raw, mut v)) = read(rs) else {
        return;
    };
    let Some(counts) = merge_in(rs, profile, &mut v, Some(&raw), keys, at) else {
        return;
    };
    if counts.added == 0 {
        return;
    }
    let written = serde_json::to_vec_pretty(&v)
        .map_err(std::io::Error::other)
        .and_then(|bytes| write_atomic_keep_mode(dir, CLAUDE_JSON, &bytes));
    match written {
        Ok(()) => daemon::log_line(rs, &count_line_in(profile, counts)),
        Err(e) => {
            let line = skip_line_in(profile, Skip::Write);
            eprintln!("warning: {line} ({e})");
            daemon::log_line(rs, &line);
        }
    }
}

#[cfg(test)]
thread_local! {
    /// Run on both paths after the backup ([`back_up`]) and just before
    /// a folder's `.claude.json` is read again for the write, with the folder. Unset
    /// outside the test that sets it.
    pub(in crate::commands::profile) static BEFORE_REREAD:
        std::cell::Cell<Option<fn(&Path)>> = const { std::cell::Cell::new(None) };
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
