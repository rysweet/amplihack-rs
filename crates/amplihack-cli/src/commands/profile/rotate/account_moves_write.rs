//! Issue #3884: the write of approved account moves into `~/.claude.json`,
//! shared by the rotator's move (`swap_finish::finish`) and an accepted
//! `profile login` ([`at_sign_in`]).
//!
//! Each write runs in this order:
//! 1. [`back_up`] reads the file and, when it lacks a pair, keeps the
//!    day's backup;
//! 2. [`read_home`] reads the file again;
//! 3. [`merge`] adds the missing pairs to what that read found;
//! 4. the file is replaced atomically.
//!
//! The backup's write and sync come before the read the merge uses, so a
//! write by another process that lands after the backup is kept. One that
//! lands between that read and the replace is lost: the replace puts back
//! what was read, with the pairs added. That window holds the merge, the
//! write and sync of the new copy, and the rename.

use super::super::super::daemon;
use super::super::super::ledger::RotateState;
use super::{
    Counts, Plans, Skip, add_pairs, claude_json_backup, count_line, enabled, login_key, missing,
    skip_line, skipped,
};
use crate::commands::profile::auto_switch::kit::{
    CLAUDE_JSON, MAX_CLAUDE_JSON, now, read_bounded_nofollow, write_atomic_keep_mode,
};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::identify::Account;
use crate::commands::profile::store::ProfileStore;
use serde_json::Value;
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

/// Keeps `raw` as the backup for the UTC day of `at`. `false` when it could
/// not be kept: one warning with the error, and one rotate log line.
fn keep_or_skip(rs: &RotateState, raw: &[u8], at: i64) -> bool {
    let Err(e) = claude_json_backup::keep(rs, raw, at) else {
        return true;
    };
    eprintln!(
        "warning: ~/.claude.json was not backed up ({e}); no account-move approval was added"
    );
    daemon::log_line(rs, &skip_line(Skip::Backup));
    false
}

/// Step 1: when `home`'s `.claude.json`, read now, lacks a pair among
/// `keys`, keeps its bytes as the backup for the UTC day of `at`. `false`
/// only when that backup was due and could not be kept: the write then
/// adds no pair. A missing or unreadable file is left to the read that
/// follows.
pub fn back_up(rs: &RotateState, home: &Path, keys: &[String], at: i64) -> bool {
    match read_home(home) {
        HomeJson::Found(raw, v) if missing(&v, keys).is_some_and(|m| !m.pairs.is_empty()) => {
            keep_or_skip(rs, &raw, at)
        }
        _ => true,
    }
}

/// Step 3: merges the pairs among `keys` into `v`, read from `raw` (`None`
/// for a file that did not exist). A pair missing from an existing file
/// needs the backup for the UTC day of `at`: [`back_up`] has normally kept
/// it, and a backup already kept that day is not written again, so only a
/// pair that went missing between the two reads makes the backup here.
/// `None`, with `v` unchanged, when its [`super::APPROVED_MOVES`] value is
/// not an object or the backup failed; each is one warning and one rotate
/// log line.
pub fn merge(
    rs: &RotateState,
    v: &mut Value,
    raw: Option<&[u8]>,
    keys: &[String],
    at: i64,
) -> Option<Counts> {
    let Some(m) = missing(v, keys) else {
        skipped(rs, Skip::Moves);
        return None;
    };
    if let Some(raw) = raw.filter(|_| !m.pairs.is_empty())
        && !keep_or_skip(rs, raw, at)
    {
        return None;
    }
    add_pairs(v, keys)
}

/// Issue #3884: after an accepted `profile login` of `name` to `account`,
/// once `name`'s new record of `account` was saved and while that command
/// holds the state lock, adds to `home`'s `.claude.json` the pairs among
/// the plan logins recorded in `account`'s organization, `account` among
/// them. Nothing is written when the setting is off, `name` is no plan
/// login, `account` cannot be keyed, the file is missing, or no pair is
/// missing. When the marks, the root or the file cannot be read, nothing
/// is written, with one warning and one rotate log line ([`Skip`]). A write
/// that fails is one warning and one rotate log line: the login stands.
pub fn at_sign_in(store: &ProfileStore, home: &Path, name: &ProfileName, account: &Account) {
    let (Some(own), Some(org)) = (login_key(account), account.org()) else {
        return;
    };
    if !enabled() {
        return;
    }
    let rs = RotateState::new(store.root());
    let plans = match Plans::load(store, home) {
        Ok(p) => p,
        Err(s) => return skipped(&rs, s),
    };
    if !plans.contains(name) {
        return;
    }
    let mut keys = plans.keys_in(org);
    keys.push(own);
    let at = now();
    if !back_up(&rs, home, &keys, at) {
        return;
    }
    before_reread(home);
    let (raw, mut v) = match read_home(home) {
        HomeJson::Found(raw, v) => (raw, v),
        HomeJson::Missing => return,
        HomeJson::Unreadable => return skipped(&rs, Skip::Home),
    };
    let Some(counts) = merge(&rs, &mut v, Some(&raw), &keys, at) else {
        return;
    };
    if counts.added == 0 {
        return;
    }
    let written = serde_json::to_vec_pretty(&v)
        .map_err(std::io::Error::other)
        .and_then(|bytes| write_atomic_keep_mode(home, CLAUDE_JSON, &bytes));
    match written {
        Ok(()) => daemon::log_line(&rs, &count_line(counts)),
        Err(e) => {
            eprintln!(
                "warning: Claude Code's account-move approvals were not added to ~/.claude.json: {e}"
            );
            daemon::log_line(&rs, &skip_line(Skip::Write));
        }
    }
}

#[cfg(test)]
thread_local! {
    /// Run on both paths after the backup ([`back_up`]) and just before
    /// `~/.claude.json` is read again for the write, with `$HOME`. Unset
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
