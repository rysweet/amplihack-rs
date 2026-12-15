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
//! the union of the profiles' own account records ([`known_keys`]), the
//! accounts any folder's `.claude.json` already knows ([`config_keys_in`])
//! and the keys the caller adds, under the state lock.
//! It runs:
//! - after an accepted `profile login` ([`at_sign_in`]), which holds the
//!   lock already, with the signed-in account;
//! - after `profile add` and a hand `profile switch` that moved a login
//!   ([`after_command`]);
//! - after each rotator cycle that is not a dry run ([`after_cycle`]),
//!   which covers the rotator's start (its first cycle) and its own moves.
//!   A pair a running session drops when it rewrites its file comes back
//!   here.
//!
//! Each runs only with the setting on. [`after_command`] and
//! [`after_cycle`] wait for the lock for at most the cycle's `LOCK_WAIT`;
//! when it stays busy they log one line, and the next cycle writes.

use super::super::super::cycle::{Ctx, LOCK_WAIT};
use super::super::super::ledger::RotateState;
use super::{Folder, Skip, config_keys_in, enabled, known_keys, login_key, skipped, write_folder};
use crate::commands::profile::auto_switch::kit::{State, now};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::identify::Account;
use crate::commands::profile::store::ProfileStore;
use std::path::Path;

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
/// union of the [`known_keys`] of `store`, the accounts any of those
/// folders' `.claude.json` names ([`config_keys_in`]) and `extra`. The caller
/// holds the state lock and checked the setting. A root that cannot be read
/// writes nothing, with one warning and one rotate log line; a folder that
/// cannot be written is skipped on its own ([`write_folder`]).
pub fn sync(rs: &RotateState, store: &ProfileStore, home: &Path, extra: &[String]) {
    let mut keys = match known_keys(store) {
        Ok(k) => k,
        Err(s) => return skipped(rs, s),
    };
    let folders = folders(store, home);
    keys.extend(folders.iter().flat_map(config_keys_in));
    keys.extend_from_slice(extra);
    keys.sort();
    keys.dedup();
    if keys.len() < 2 {
        return;
    }
    let at = now();
    for folder in &folders {
        write_folder(rs, folder, &keys, at);
    }
}

/// [`sync`] under the state lock, waited for at most `LOCK_WAIT`. A lock
/// that stays busy, or cannot be opened, is one warning and one rotate log
/// line, and writes nothing.
fn sync_locked(rs: &RotateState, store: &ProfileStore, home: &Path) {
    let lock = State::new(store.root()).and_then(|s| s.try_lock(LOCK_WAIT));
    match lock {
        Ok(Some(lock)) => {
            sync(rs, store, home, &[]);
            drop(lock);
        }
        Ok(None) => skipped(rs, Skip::Busy),
        Err(_) => skipped(rs, Skip::Root),
    }
}

/// Issues #3884 and #3916: after an accepted `profile login` to `account`,
/// once its record was saved and while that command holds the state lock,
/// writes every folder with `account` among the keys. Nothing is written
/// when the setting is off. A write that fails never undoes the login.
pub fn at_sign_in(store: &ProfileStore, home: &Path, account: &Account) {
    if !enabled() {
        return;
    }
    let own: Vec<String> = login_key(account).into_iter().collect();
    sync(&RotateState::new(store.root()), store, home, &own);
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
        sync_locked(&RotateState::new(store.root()), store, home);
    }
}

/// After each rotator cycle, its first at start among them, and after a
/// watch cycle that failed: writes every folder when its
/// `approve_account_moves` setting is on and the cycle is not a dry run.
/// A paused rotator runs no cycle, and so writes nothing.
pub fn after_cycle(ctx: &Ctx) {
    if ctx.read_only || !ctx.settings.approve_account_moves {
        return;
    }
    sync_locked(&ctx.rs, &ctx.store, &ctx.home);
}
