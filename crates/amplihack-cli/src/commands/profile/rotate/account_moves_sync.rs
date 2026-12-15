//! Issue #3916: the approved account moves written into every Claude config
//! folder the host's sessions use, and the points that write them.
//!
//! The folders ([`folders`]) are `$HOME`, whose file is
//! `$HOME/.claude.json`, and each profile's own folder in the store, whose
//! file is `<profile dir>/.claude.json`. A folder reached twice, compared by
//! its canonical path, is written once. Nothing outside the profile root is
//! searched.
//!
//! [`sync`] writes, into each folder, both directions of every pair among
//! the union of the profiles' own account records ([`known_keys`]) and the
//! accounts any folder's `.claude.json` already knows ([`config_keys_in`]),
//! under the state lock.
//! It runs:
//! - after an accepted `profile login` ([`at_sign_in`]), which holds the
//!   lock already and has saved the signed-in account's record;
//! - after `profile add` and a hand `profile switch` that moved a login
//!   ([`after_command`]);
//! - after each rotator cycle that is not a dry run ([`after_cycle`]),
//!   which covers the rotator's start (its first cycle) and its own moves.
//!   A pair a running session drops when it rewrites its file comes back
//!   here;
//! - after a cycle of the watch that failed ([`after_failed_cycle`]), but
//!   not one that stopped because the external rotator holds its lock. The
//!   one-shot `profile rotate` ends at a failed cycle and writes nothing.
//!
//! Each runs only with the setting on. [`after_command`] and
//! [`after_cycle`] wait for the lock for at most the cycle's `LOCK_WAIT`;
//! when it stays busy they log one line and write nothing.

use super::super::super::cycle::{Ctx, LOCK_WAIT};
use super::super::super::daemon;
use super::super::super::ledger::RotateState;
use super::{
    Folder, Skip, SkipLog, config_keys_in, count_line_in, enabled, known_keys, write_folder,
};
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::{State, now};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::store::ProfileStore;
use std::path::Path;
use std::time::Duration;

/// The config folders of the host: `$HOME` first, then each profile in
/// `store` that resolves to a real folder, by name. A folder whose canonical
/// path was already listed is left out.
pub fn folders(store: &ProfileStore, home: &Path) -> Vec<Folder> {
    let canonical = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    let mut seen = vec![canonical(home)];
    let mut out = vec![Folder::Home(home.to_path_buf())];
    let names = store.list().unwrap_or_default();
    for name in names.iter().filter_map(|n| ProfileName::parse(n).ok()) {
        let Ok(dir) = store.resolve(&name) else {
            continue;
        };
        let c = canonical(&dir);
        if !seen.contains(&c) {
            seen.push(c);
            out.push(Folder::Profile(name, dir));
        }
    }
    out
}

/// Writes into every folder of [`folders`] each ordered pair among the
/// union of the [`known_keys`] of `store` and the accounts any of those
/// folders' `.claude.json` names ([`config_keys_in`]), with one rotate log
/// line of counts for each folder written. The caller holds the state lock
/// and checked the setting. A root that cannot be read writes nothing; a
/// folder that cannot be written is skipped on its own ([`write_folder`]).
/// Each is logged through `skips`.
pub fn sync(rs: &RotateState, store: &ProfileStore, home: &Path, skips: &SkipLog) {
    let mut keys = match known_keys(store) {
        Ok(k) => k,
        Err(s) => return skips.refused(rs, None, &s.into()),
    };
    let folders = folders(store, home);
    keys.extend(folders.iter().flat_map(config_keys_in));
    keys.sort();
    keys.dedup();
    if keys.len() < 2 {
        return;
    }
    let at = now();
    for folder in &folders {
        let profile = folder.profile();
        match write_folder(rs, folder, &keys, at) {
            Ok(counts) => {
                skips.cleared(profile);
                if counts.added > 0 {
                    daemon::log_line(rs, &count_line_in(profile, counts));
                }
            }
            Err(r) => skips.refused(rs, profile, &r),
        }
    }
}

/// [`sync`] under the state lock, waited for at most `wait`. A lock that
/// stays busy, or cannot be opened, writes nothing and is logged through
/// `skips`.
pub fn sync_locked(
    rs: &RotateState,
    store: &ProfileStore,
    home: &Path,
    skips: &SkipLog,
    wait: Duration,
) {
    let lock = State::new(store.root()).and_then(|s| s.try_lock(wait));
    match lock {
        Ok(Some(lock)) => {
            sync(rs, store, home, skips);
            drop(lock);
        }
        Ok(None) => skips.refused(rs, None, &Skip::Busy.into()),
        Err(_) => skips.refused(rs, None, &Skip::Root.into()),
    }
}

/// Issues #3884 and #3916: after an accepted `profile login`, once the
/// account's record was saved and while that command holds the state lock,
/// writes every folder. Nothing is written when the setting is off. A write
/// that fails never undoes the login.
pub fn at_sign_in(store: &ProfileStore, home: &Path) {
    if enabled() {
        let rs = RotateState::new(store.root());
        sync(&rs, store, home, &SkipLog::default());
    }
}

/// After `profile add` and a hand `profile switch` that moved a login:
/// writes every folder with `home` as `$HOME` when the setting's variable
/// leaves it on. No `home`, or a store with no state folder yet, writes
/// nothing and creates nothing.
pub fn after_command(store: &ProfileStore, home: Option<&Path>) {
    if !enabled() {
        return;
    }
    // A store with no state folder holds no record yet; the lock would make
    // one, and nothing outside the rotator may create it (issue #1618).
    let used = State::new(store.root()).is_ok_and(|s| s.exists());
    if let Some(home) = home.filter(|_| used) {
        let rs = RotateState::new(store.root());
        sync_locked(&rs, store, home, &SkipLog::default(), LOCK_WAIT);
    }
}

/// After each rotator cycle, its first at start among them: writes every
/// folder when its `approve_account_moves` setting is on and the cycle is
/// not a dry run. A paused rotator runs no cycle, and so writes nothing.
pub fn after_cycle(ctx: &Ctx) {
    if ctx.read_only || !ctx.settings.approve_account_moves {
        return;
    }
    let skips = &ctx.approval_skips;
    sync_locked(&ctx.rs, &ctx.store, &ctx.home, skips, LOCK_WAIT);
}

/// After a cycle of the watch that failed with `e`: logs the failure, then
/// writes as [`after_cycle`] does. While the external rotator holds its
/// lock nothing is written, since it may be moving a login.
pub fn after_failed_cycle(ctx: &Ctx, e: &ProfileError) {
    daemon::log_line(&ctx.rs, &daemon::failure(e));
    if !matches!(e, ProfileError::RotatePrototypeRunning) {
        after_cycle(ctx);
    }
}
