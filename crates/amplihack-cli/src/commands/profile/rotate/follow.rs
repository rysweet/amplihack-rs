//! Issue #2339: a running rotator follows `amplihack install` and
//! `amplihack update`. Both publish a new binary behind the same link
//! (`~/.local/bin/amplihack`, issue #1954) and leave the running process on
//! the old one. At the top of each watch cycle the rotator compares its own
//! image (`<proc>/self/exe`) with the path it tracks, and when they differ it
//! replaces itself with the installed binary, with the same pid and argv.
//! `rotate status` reports a rotator whose binary differs from the
//! installed one (`binary:`).
//!
//! The tracked path is chosen once, at watch start: the published link,
//! then `argv[0]` when it is absolute, and only one that is the rotator's
//! own image at that moment. A rotator started from any other binary, or on
//! a host without `/proc` (macOS), tracks nothing and never re-executes;
//! status reports it as `unknown` there, with the restart command.
//!
//! Transitions: `Stay` (same image, nothing tracked, or no `/proc`);
//! `Unusable` (the tracked path is missing or not an executable file: log
//! once, keep running); `Defer` (replaced, but a read or token refresh is
//! in flight: wait for the next natural cycle); `Reexec` (replaced and
//! quiet: log, check the stop flag, exec).
//!
//! Invariants:
//! - I1: re-exec happens only at the top of the watch loop, with no state
//!   lock held and no swap or journal write in progress.
//! - I2: the pid stays the same (`execve`), so `rotate.pid`, the owner
//!   marker and a systemd unit's main pid stay valid, and no second rotator
//!   can start.
//! - I3: the argv is the same, `--spawned` and `--supervised` included; the
//!   environment and working directory are inherited, so the root pin
//!   stays.
//! - I4: the ledger and swap records on disk are untouched; in-memory state
//!   is lost only as in a manual restart.
//! - I5: the target is the tracked stable path, never `<proc>/self/exe`.
//! - I6: a missing or unusable installed binary means one log line, a
//!   rotator that keeps running and a stale report; no gate and no retry.
//! - I7: a stop flag set before the final check means exit, not re-exec.
//!   A signal that lands between that check and the new image installing
//!   its handlers takes the default action and ends the process, leaving
//!   a stale pid file; that gap is a few microseconds.
//! - I8: when the exec fails, the failure is logged once for that binary
//!   and the rotator continues on its old image.
//! - I9: no read and no token refresh is in flight at the exec; otherwise
//!   the exec waits for the next cycle.
//! - I10: a watch that is not `--spawned` and finds its own pid in
//!   `rotate.pid` is continuing after a re-exec: it does not take the lock,
//!   claim the pid file or rewrite the owner marker. A new process cannot
//!   hold the pid of a running rotator, so only a pid file left by a dead
//!   rotator whose pid was reused can match by chance.

use super::cycle::Ctx;
use super::daemon::{log_line, proc_root};
use super::ledger::RotateState;
use crate::commands::profile::auto_switch::kit::read_bounded_nofollow;
use amplihack_utils::rotator_status::{RotatorBinary, rotator_binary};
use std::ffi::{OsStr, OsString};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

const MAX_PID_FILE: u64 = 32;
const RESTART: &str = "amplihack profile rotate stop && amplihack profile rotate start";

type Id = (u64, u64);

/// Device and inode of the file `p` names, following links.
fn identity(p: &Path) -> Option<Id> {
    std::fs::metadata(p).ok().map(|m| (m.dev(), m.ino()))
}

/// Device and inode of `p` when it is an executable regular file.
fn usable(p: &Path) -> Option<Id> {
    let m = std::fs::metadata(p).ok()?;
    (m.is_file() && m.mode() & 0o111 != 0).then(|| (m.dev(), m.ino()))
}

/// The published link for `home`: `~/.local/bin/amplihack`.
pub(super) fn installed_link(home: &Path) -> PathBuf {
    crate::path_conflicts::preferred_user_bin(home).join("amplihack")
}

/// The path the rotator tracks: the first of the published link and an
/// absolute `argv0` that is the image `<proc_root>/self/exe` names. `None`
/// when neither is, or there is no `/proc`.
pub(super) fn tracked_path(
    home: &Path,
    argv0: Option<&OsStr>,
    proc_root: &Path,
) -> Option<PathBuf> {
    let own = identity(&proc_root.join("self").join("exe"))?;
    let argv0 = argv0.map(Path::new).filter(|p| p.is_absolute());
    [Some(installed_link(home)), argv0.map(Path::to_path_buf)]
        .into_iter()
        .flatten()
        .find(|p| identity(p) == Some(own))
}

/// What the watch loop does at the top of a cycle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Step {
    Stay,
    Unusable,
    Defer,
    Reexec(PathBuf),
}

/// The decision for one cycle start. `quiet` says whether no read and no
/// token refresh is in flight; it is asked only when the binary changed.
pub(super) fn decide(
    tracked: Option<&Path>,
    proc_root: &Path,
    quiet: impl FnOnce() -> bool,
    stop: &AtomicBool,
) -> Step {
    let Some(tracked) = tracked else {
        return Step::Stay;
    };
    let Some(own) = identity(&proc_root.join("self").join("exe")) else {
        return Step::Stay;
    };
    match usable(tracked) {
        None => Step::Unusable,
        Some(id) if id == own => Step::Stay,
        Some(_) if !quiet() => Step::Defer,
        Some(_) if stop.load(Ordering::SeqCst) => Step::Stay,
        Some(_) => Step::Reexec(tracked.to_path_buf()),
    }
}

/// Replaces this process with `target`, run with `argv` (`argv[0]` kept as
/// given). Returns only when the exec failed.
pub(super) fn exec(target: &Path, argv: &[OsString]) -> std::io::Error {
    use std::os::unix::process::CommandExt;
    let mut cmd = std::process::Command::new(target);
    if let Some((first, rest)) = argv.split_first() {
        cmd.arg0(first).args(rest);
    }
    cmd.exec()
}

/// Whether `rotate.pid` holds this process's pid (I10).
pub(super) fn holds_own_pid(rs: &RotateState) -> bool {
    let own = format!("{}\n", std::process::id());
    matches!(read_bounded_nofollow(&rs.pid, MAX_PID_FILE), Ok(Some((raw, _))) if raw == own.as_bytes())
}

/// Whether no usage read and no token refresh is in flight (I9).
fn quiet(ctx: &Ctx) -> bool {
    let reads = ctx
        .in_flight
        .as_ref()
        .is_none_or(|m| m.lock().is_ok_and(|mut r| r.idle()));
    reads && super::inflight::finish_refreshes(Duration::ZERO)
}

/// The watch loop's follower, made once at watch start.
pub(super) struct Follow {
    tracked: Option<PathBuf>,
    proc_root: PathBuf,
    argv: Vec<OsString>,
    noted: Option<Step>,
    failed: Option<Id>,
}

impl Follow {
    pub(super) fn start(home: &Path) -> Self {
        let proc_root = proc_root();
        let argv: Vec<OsString> = std::env::args_os().collect();
        let tracked = tracked_path(home, argv.first().map(OsString::as_os_str), &proc_root);
        Self {
            tracked,
            proc_root,
            argv,
            noted: None,
            failed: None,
        }
    }

    /// Whether this rotator re-executes when its binary is replaced.
    pub(super) fn follows(&self) -> bool {
        self.tracked.is_some()
    }

    /// The check at the top of each watch cycle, after the stop check.
    pub(super) fn at_cycle_start(&mut self, ctx: &Ctx, stop: &AtomicBool, rs: &RotateState) {
        let step = decide(
            self.tracked.as_deref(),
            &self.proc_root,
            || quiet(ctx),
            stop,
        );
        let Step::Reexec(target) = step else {
            if step != Step::Stay && self.noted.as_ref() != Some(&step) {
                log_line(rs, note(&step));
            }
            self.noted = (step != Step::Stay).then_some(step);
            return;
        };
        let id = identity(&target);
        if id.is_some() && id == self.failed {
            return;
        }
        let shown = target.display();
        log_line(
            rs,
            &format!("follow: the installed binary changed; re-executing {shown}"),
        );
        if stop.load(Ordering::SeqCst) {
            return;
        }
        let e = exec(&target, &self.argv);
        self.failed = id;
        log_line(
            rs,
            &format!("follow: re-exec failed ({e}); this rotator keeps its binary"),
        );
    }
}

fn note(step: &Step) -> &'static str {
    match step {
        Step::Unusable => {
            "follow: the installed binary is missing or not executable; this rotator keeps its binary"
        }
        _ => "follow: the installed binary changed; re-executing after the reads in flight end",
    }
}

/// The installed binary `status` compares with: the published link when it
/// is executable, otherwise this executable.
fn installed(home: Option<&Path>) -> Option<PathBuf> {
    home.map(installed_link)
        .filter(|p| usable(p).is_some())
        .or_else(|| std::env::current_exe().ok())
}

/// The `binary:` line of `rotate status`.
pub(super) fn status_line(rs: &RotateState, home: Option<&Path>, proc_root: &Path) -> String {
    let installed = installed(home);
    match rotator_binary(&rs.pid, proc_root, installed.as_deref()) {
        RotatorBinary::NotRunning => "binary: -".into(),
        RotatorBinary::Current => "binary: current".into(),
        RotatorBinary::Replaced(pid) if super::self_record::follows_install(rs, pid) => {
            format!(
                "binary: replaced; the rotator (pid {pid}) switches to the installed binary at its next cycle"
            )
        }
        RotatorBinary::Replaced(pid) => {
            format!(
                "binary: replaced; the rotator (pid {pid}) runs an older binary; restart it: {RESTART}"
            )
        }
        RotatorBinary::Unknown => format!(
            "binary: unknown; this host has no /proc to compare the rotator's binary with; \
             after an install or update, restart it: {RESTART}"
        ),
    }
}

#[cfg(test)]
#[path = "tests_issue_2339.rs"]
mod tests;
#[cfg(test)]
#[path = "tests_issue_2339_exec.rs"]
mod tests_exec;
