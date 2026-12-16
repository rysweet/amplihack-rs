//! The repository's own pre-commit and pre-push hooks in a fresh checkout
//! (issue #2626).
//!
//! A clone starts with no hooks, so every commit and push made there before
//! something later ran `pre-commit install` skipped the repository's checks.
//! [`install_repo_hooks`] puts both hook types in place right after a clone,
//! and when an existing clone is reused. It mirrors `repo_hooks_install` in
//! `amplifier-bundle/tools/workflow_repo_hooks.sh`:
//!
//! - no `.pre-commit-config.yaml`: nothing to do;
//! - both hooks present and executable in `git rev-parse --git-path hooks`
//!   (which honours `core.hooksPath`): nothing to do;
//! - `core.hooksPath` set: a warning, and nothing installed over it;
//! - `pre-commit` not on PATH: a warning naming the install command;
//! - otherwise `pre-commit install --allow-missing-config --hook-type pre-commit
//!   --hook-type pre-push`.
//!
//! It never fails the caller's clone, writes no git configuration and sets no
//! hook-skipping variable. Messages go to stderr.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::command_in;

/// The hooks a checkout needs.
pub const REPO_HOOK_NAMES: [&str; 2] = ["pre-commit", "pre-push"];

/// The command that installs both hook types.
/// `--allow-missing-config` because the hooks folder is shared by every
/// worktree of a clone, and a worktree on a branch without the config must
/// still be able to push.
pub const REPO_HOOKS_INSTALL_CMD: &str =
    "pre-commit install --allow-missing-config --hook-type pre-commit --hook-type pre-push";

const TOOL_INSTALL_CMD: &str = "python3 -m pip install --user pre-commit";

/// What [`install_repo_hooks`] found or did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RepoHooksOutcome {
    /// Not a git work tree, or no `.pre-commit-config.yaml`.
    NotConfigured,
    /// Both hooks were already present and executable.
    Present,
    /// `pre-commit install` ran and both hooks are now in `hooks_dir`.
    Installed { hooks_dir: PathBuf },
    /// `core.hooksPath` is set and lacks the hooks; nothing was installed.
    HooksPathConfigured { missing: Vec<String> },
    /// The `pre-commit` tool is not on PATH.
    ToolMissing { missing: Vec<String> },
    /// `pre-commit install` ran and failed, or left a hook missing.
    InstallFailed {
        missing: Vec<String>,
        detail: String,
    },
}

/// Install the repository's pre-commit and pre-push hooks in `checkout` when
/// it has a `.pre-commit-config.yaml` and either hook is missing.
pub fn install_repo_hooks(checkout: &Path) -> RepoHooksOutcome {
    install_repo_hooks_with(checkout, &|_| {})
}

/// [`install_repo_hooks`] with `configure` applied to every child it spawns,
/// so a caller (or a test) can set the child's PATH and HOME.
pub fn install_repo_hooks_with(
    checkout: &Path,
    configure: &dyn Fn(&mut Command),
) -> RepoHooksOutcome {
    let outcome = install_inner(checkout, configure);
    let shown = checkout.display();
    match &outcome {
        RepoHooksOutcome::NotConfigured | RepoHooksOutcome::Present => {}
        RepoHooksOutcome::Installed { hooks_dir } => eprintln!(
            "INFO: installed the repository's pre-commit and pre-push hooks in {} for {shown} (#2626).",
            hooks_dir.display()
        ),
        RepoHooksOutcome::HooksPathConfigured { missing } => eprintln!(
            "WARNING: the checkout {shown} has no executable {} hook, and core.hooksPath is set, so that path must provide them; nothing is installed over it (#2626).",
            missing.join(" ")
        ),
        RepoHooksOutcome::ToolMissing { missing } => eprintln!(
            "WARNING: the checkout {shown} has no executable {} hook, and the pre-commit tool is not on PATH, so git commit and git push there run none of the repository's hooks. Install the tool with '{TOOL_INSTALL_CMD}', then run '{REPO_HOOKS_INSTALL_CMD}' in the checkout (#2626).",
            missing.join(" ")
        ),
        RepoHooksOutcome::InstallFailed { missing, detail } => eprintln!(
            "WARNING: '{REPO_HOOKS_INSTALL_CMD}' failed in {shown}, so the {} hook is still missing (#2626): {detail}",
            missing.join(" ")
        ),
    }
    outcome
}

fn install_inner(checkout: &Path, configure: &dyn Fn(&mut Command)) -> RepoHooksOutcome {
    let Some(top) = git_line(checkout, &["rev-parse", "--show-toplevel"], configure) else {
        return RepoHooksOutcome::NotConfigured;
    };
    let top = PathBuf::from(top);
    if !top.join(".pre-commit-config.yaml").is_file() {
        return RepoHooksOutcome::NotConfigured;
    }
    let Some(hooks_dir) = git_line(
        &top,
        &["rev-parse", "--path-format=absolute", "--git-path", "hooks"],
        configure,
    )
    .map(PathBuf::from) else {
        return RepoHooksOutcome::NotConfigured;
    };
    let missing = missing_hooks(&hooks_dir);
    if missing.is_empty() {
        return RepoHooksOutcome::Present;
    }
    if git_line(&top, &["config", "--get", "core.hooksPath"], configure).is_some() {
        return RepoHooksOutcome::HooksPathConfigured { missing };
    }

    let mut install = Command::new("pre-commit");
    install
        .args([
            "install",
            "--allow-missing-config",
            "--hook-type",
            "pre-commit",
            "--hook-type",
            "pre-push",
        ])
        .current_dir(&top)
        .stdin(Stdio::null());
    crate::scrub(&mut install);
    configure(&mut install);
    match install.output() {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            RepoHooksOutcome::ToolMissing { missing }
        }
        Err(err) => RepoHooksOutcome::InstallFailed {
            missing,
            detail: err.to_string(),
        },
        Ok(output) => {
            let still = missing_hooks(&hooks_dir);
            if output.status.success() && still.is_empty() {
                RepoHooksOutcome::Installed { hooks_dir }
            } else {
                let mut detail = String::from_utf8_lossy(&output.stderr).trim().to_string();
                if detail.is_empty() {
                    detail = format!("exit status {}", output.status);
                }
                RepoHooksOutcome::InstallFailed {
                    missing: if still.is_empty() { missing } else { still },
                    detail,
                }
            }
        }
    }
}

/// The hook names from [`REPO_HOOK_NAMES`] that are missing or not
/// executable in `hooks_dir`.
pub fn missing_hooks(hooks_dir: &Path) -> Vec<String> {
    REPO_HOOK_NAMES
        .iter()
        .filter(|name| !is_executable_file(&hooks_dir.join(name)))
        .map(|name| (*name).to_string())
        .collect()
}

#[cfg(unix)]
fn is_executable_file(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[cfg(not(unix))]
fn is_executable_file(path: &Path) -> bool {
    path.is_file()
}

/// The first line of a successful git command's stdout, or `None`.
fn git_line(dir: &Path, args: &[&str], configure: &dyn Fn(&mut Command)) -> Option<String> {
    let mut git = command_in(dir);
    git.args(args).stdin(Stdio::null()).stderr(Stdio::null());
    configure(&mut git);
    let output = git.output().ok()?;
    if !output.status.success() {
        return None;
    }
    let line = String::from_utf8_lossy(&output.stdout)
        .lines()
        .next()
        .unwrap_or_default()
        .trim()
        .to_string();
    (!line.is_empty()).then_some(line)
}
