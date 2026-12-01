//! Git-related protection checks.
//!
//! - Main branch protection: blocks a commit whose repository is on `main`
//!   or `master` (issue #3535: the repository the commit runs in, not the
//!   session's own directory).
//! - Each repository's branch is read with `git branch --show-current`, with
//!   a 5-second timeout.
//!
//! [`super::commit_target`] finds the commits on the command line and where
//! each one runs. Their directories start from the base directory: the hook
//! input's `cwd` when it is an existing directory, otherwise the process's
//! working directory. This module reads that and `HOME`, reads each
//! target's branch, and denies when any of them is `main` or `master`. The
//! message gives the directory whose branch it read. A branch that cannot be
//! read (not a repository, a detached HEAD, git missing, the timeout) clears
//! only that target: the check fails open.

use super::commit_target::{self, MAX_TARGETS, Target};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Check whether a commit on `command` would land on `main` or `master`.
///
/// `input_cwd` is the hook input's `cwd`. Returns `Some(block_json)` when
/// any commit's repository is on a protected branch, `None` otherwise.
/// Fails open: a repository whose branch cannot be read is not judged.
pub fn check_main_branch(command: &str, input_cwd: Option<&Path>) -> anyhow::Result<Option<Value>> {
    if !command.contains("commit") {
        return Ok(None);
    }
    let base = input_cwd
        .filter(|dir| dir.is_dir())
        .map(Path::to_path_buf)
        .or_else(|| std::env::current_dir().ok());
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|home| home.is_absolute());
    let finding = commit_target::find(command, base.as_deref(), home.as_deref());
    let mut targets = finding.targets;
    if finding.fallback
        && super::normalize_command(command).contains("git commit")
        && !targets.contains(&Target::Base)
    {
        targets.push(Target::Base);
    }
    for target in targets.iter().take(MAX_TARGETS) {
        let Some(branch) = get_branch(target, base.as_deref()) else {
            continue; // Fail-open.
        };
        if branch == "main" || branch == "master" {
            let message = super::MAIN_BRANCH_ERROR
                .replace("{branch}", &branch)
                .replace("{dir}", &shown(target, base.as_deref()));
            return Ok(Some(super::deny(&message)));
        }
    }
    Ok(None)
}

/// The directory a target's branch is read in, as the message gives it.
fn shown(target: &Target, base: Option<&Path>) -> String {
    match (target, base) {
        (Target::WorkDir(dir) | Target::GitDir(dir), _) => dir.display().to_string(),
        (Target::Base, Some(dir)) => dir.display().to_string(),
        (Target::Base, None) => "the hook's working directory".to_string(),
    }
}

/// Git command timeout (matches Python's 5-second timeout).
const GIT_TIMEOUT: Duration = Duration::from_secs(5);

/// The branch of the repository a target names.
///
/// Returns `None` if:
/// - git is not installed
/// - the directory is not in a git repository, or HEAD is detached
/// - the command times out (5 seconds)
/// - any other error
fn get_branch(target: &Target, base: Option<&Path>) -> Option<String> {
    let mut command = match (target, base) {
        (Target::WorkDir(dir), _) => amplihack_git::command_in(dir),
        (Target::Base, Some(dir)) => amplihack_git::command_in(dir),
        (Target::GitDir(dir), _) => {
            let mut command = amplihack_git::command();
            command.arg("--git-dir").arg(dir);
            command
        }
        (Target::Base, None) => amplihack_git::command(),
    };
    let mut child = command
        .args(["--no-pager", "branch", "--show-current"])
        .env("GIT_PAGER", "cat")
        .env("PAGER", "cat")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;

    // Poll for completion with timeout.
    let start = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => {
                let output = child.wait_with_output().ok()?;
                let branch = String::from_utf8_lossy(&output.stdout).trim().to_string();
                return if branch.is_empty() {
                    None
                } else {
                    Some(branch)
                };
            }
            Ok(Some(_)) => return None, // Non-zero exit.
            Ok(None) => {
                if start.elapsed() > GIT_TIMEOUT {
                    let _ = child.kill();
                    let _ = child.wait();
                    tracing::warn!("git branch --show-current timed out after 5s");
                    return None;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(_) => return None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn get_branch_returns_something_or_none() {
        let branch = get_branch(&Target::Base, None);
        if let Some(name) = &branch {
            assert!(!name.is_empty(), "branch name should not be empty");
        }
    }

    #[test]
    fn check_main_branch_does_not_panic() {
        let result = check_main_branch("git commit -m 'x'", None);
        assert!(result.is_ok(), "check_main_branch should not error");
        // Result is either Some (on protected branch) or None (not protected / not a repo).
        if let Some(val) = result.unwrap() {
            assert!(
                val.get("block").is_some(),
                "block JSON should have 'block' key"
            );
        }
    }

    #[test]
    fn git_branch_probe_is_non_paged() {
        let source = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/pre_tool_use/git.rs"),
        )
        .expect("git.rs must be readable");
        let production_source = source
            .split("#[cfg(test)]")
            .next()
            .expect("production source section");

        assert!(
            production_source.contains("--no-pager")
                || production_source.contains(".env(\"GIT_PAGER\", \"cat\")"),
            "PreToolUse git probes must use `git --no-pager` or set GIT_PAGER=cat so recipe agent subprocesses cannot hang behind an interactive pager"
        );
    }
}
