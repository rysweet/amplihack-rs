//! Issue #3827: `amplihack install` and `uninstall` for agy, Google's
//! Antigravity CLI.
//!
//! An explicit install writes amplihack's hooks where agy reads them in the
//! chosen scope: `~/.gemini/config/hooks.json` for the global scope and
//! `<repo>/.agents/hooks.json` for the repo-local one. It does so only when
//! `agy` is on `PATH`. An automatic re-stage writes neither, as it leaves
//! `~/.claude/settings.json` alone (issue #1526). The launch code owns the
//! file format (`commands/launch/agy_hooks.rs`), so an install and a launch
//! write the same entry.
//!
//! Uninstall takes the entry out of the global file. A repo's own file is
//! left, as a repo's `.claude/settings.json` is.

use super::interactive::HookScope;
use crate::commands::launch::agy_hooks::{
    AGENTS_DIR, GLOBAL_FILE, HOOKS_FILE, exclude_from_git, owned_entry, reconcile, remove_owned,
};
use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

/// What [`install_hooks`] did.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum AgyInstall {
    NotDetected,
    /// The file that holds amplihack's hooks.
    Installed(PathBuf),
}

/// agy's global config folder under `home`.
fn global_dir(home: &Path) -> Result<PathBuf> {
    Ok(home
        .join(GLOBAL_FILE)
        .parent()
        .context("agy's global hooks file has no folder")?
        .to_path_buf())
}

/// Writes amplihack's agy hooks for `scope`, with `bin` as the hooks binary.
pub(super) fn install_hooks(
    detected: bool,
    scope: HookScope,
    home: &Path,
    repo: &Path,
    bin: &Path,
) -> Result<AgyInstall> {
    if !detected {
        return Ok(AgyInstall::NotDetected);
    }
    let dir = match scope {
        HookScope::Global => global_dir(home)?,
        HookScope::RepoLocal => repo.join(AGENTS_DIR),
    };
    let done = reconcile(&dir, &owned_entry(bin))?;
    if done.created && scope == HookScope::RepoLocal {
        // The entry names this machine's hooks binary.
        exclude_from_git(repo, &format!("{AGENTS_DIR}/{HOOKS_FILE}"))?;
    }
    Ok(AgyInstall::Installed(dir.join(HOOKS_FILE)))
}

/// Takes amplihack's hooks out of agy's global file, and says whether there
/// were any.
pub(super) fn uninstall_hooks(home: &Path) -> Result<bool> {
    remove_owned(&global_dir(home)?)
}
