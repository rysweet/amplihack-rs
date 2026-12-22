//! Issue #3827: `amplihack install` for agy, Google's Antigravity CLI.
//!
//! `amplihack agy` puts amplihack's hooks in its workspace at every launch
//! (`commands/launch/agy_hooks.rs`), so an install has little to do. An
//! explicit repo-local install writes the same entry to the checkout's
//! `.agents/hooks.json`, so that a plain `agy` started there has the hooks
//! too. It does so only when `agy` is on `PATH` and git ignores the file,
//! because the entry names this machine's hooks binary.
//!
//! A global install writes nothing for agy. Its documentation names a global
//! hooks file, but agy has not been seen to load it.

use super::interactive::HookScope;
use crate::commands::launch::agy_hooks::{owned_entry, reconcile_workspace};
use anyhow::Result;
use std::path::{Path, PathBuf};

/// What [`install_hooks`] did.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum AgyInstall {
    NotDetected,
    /// Nothing to write in the global scope: each launch adds the hooks.
    AtLaunch,
    /// Git would see the checkout's hooks file as a change to commit, so it
    /// was left as it is.
    WouldBeCommitted,
    /// The file that holds amplihack's hooks.
    Installed(PathBuf),
}

/// Writes amplihack's agy hooks for `scope`, with `bin` as the hooks binary.
pub(super) fn install_hooks(
    detected: bool,
    scope: HookScope,
    repo: &Path,
    bin: &Path,
) -> Result<AgyInstall> {
    if !detected {
        return Ok(AgyInstall::NotDetected);
    }
    if scope == HookScope::Global {
        return Ok(AgyInstall::AtLaunch);
    }
    Ok(match reconcile_workspace(repo, &owned_entry(bin))? {
        Some(file) => AgyInstall::Installed(file),
        None => AgyInstall::WouldBeCommitted,
    })
}
