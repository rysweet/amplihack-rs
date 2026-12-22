//! Issue #3827: what git makes of the workspace hooks file amplihack writes
//! for agy ([`super::agy_hooks`]).

use super::agy_hooks::{AGENTS_DIR, HOOKS_FILE};
use anyhow::{Context, Result};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

/// The root of the git checkout holding `cwd`, `None` outside a checkout or
/// when git is missing.
pub(super) fn checkout_root(cwd: &Path) -> Option<PathBuf> {
    git_line(cwd, &["rev-parse", "--show-toplevel"])
        .filter(|root| !root.is_empty())
        .map(PathBuf::from)
}

/// The line git prints for `args` in `cwd`, `None` when it fails.
fn git_line(cwd: &Path, args: &[&str]) -> Option<String> {
    let out = amplihack_git::command_in(cwd)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()
        .filter(|out| out.status.success())?;
    let text = String::from_utf8_lossy(&out.stdout);
    Some(text.trim_end_matches(['\n', '\r']).to_string())
}

/// Whether git ignores the hooks file of the checkout at `root`. It never
/// ignores a tracked one, also when an exclude line names it.
pub(super) fn ignored_by_git(root: &Path) -> bool {
    let file = format!("{AGENTS_DIR}/{HOOKS_FILE}");
    git_line(root, &["check-ignore", "-q", "--", &file]).is_some()
}

/// Whether the index of the checkout at `root` holds the hooks file, also
/// when it is gone from the folder.
pub(super) fn tracked_by_git(root: &Path) -> bool {
    let file = format!("{AGENTS_DIR}/{HOOKS_FILE}");
    git_line(root, &["ls-files", "--error-unmatch", "--", &file]).is_some()
}

/// Adds the hooks file to the `info/exclude` of the checkout at `root`.
pub(super) fn exclude_from_git(root: &Path) -> Result<()> {
    let exclude = git_line(
        root,
        &[
            "rev-parse",
            "--path-format=absolute",
            "--git-path",
            "info/exclude",
        ],
    )
    .map(PathBuf::from)
    .context("git names no exclude file")?;
    let line = format!("/{AGENTS_DIR}/{HOOKS_FILE}");
    let existing = fs::read_to_string(&exclude).unwrap_or_default();
    if existing.lines().any(|l| l.trim() == line) {
        return Ok(());
    }
    if let Some(parent) = exclude.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&exclude)
        .with_context(|| format!("cannot open {}", exclude.display()))?;
    let sep = if existing.is_empty() || existing.ends_with('\n') {
        ""
    } else {
        "\n"
    };
    writeln!(file, "{sep}# amplihack agy hooks (issue #3827)\n{line}")?;
    Ok(())
}
