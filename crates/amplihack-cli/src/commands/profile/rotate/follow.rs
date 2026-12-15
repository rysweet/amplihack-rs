//! Issue #2339: a running rotator follows `amplihack install` and
//! `amplihack update`. Both publish a new binary behind the same link
//! (`~/.local/bin/amplihack`, issue #1954) and leave the running process on
//! the old one. At the top of each watch cycle the rotator compares its own
//! image (`<proc>/self/exe`) with the path it tracks, and when they differ it
//! replaces itself with the installed binary, with the same pid and argv.
//! `rotate status` reports a rotator whose binary differs from the
//! installed one (`binary:`).
//!
//! The tracked path is chosen once, at watch start, and is only ever the
//! published link: the rotator tracks it when the link is the rotator's own
//! image at that moment, and tracks nothing otherwise. `argv[0]` is never
//! tracked. `rotate start` spawns the watch with `current_exe()`, so a
//! rotator started from a development checkout or a `~/.cargo/bin` build has
//! that build's absolute path as `argv[0]`; tracking it would re-execute a
//! file that cargo rewrites in place, with no atomic rename to protect it,
//! and would make `status` (which compares with the published link) promise
//! a switch that never comes. Such a rotator, and one on a host without
//! `/proc` (macOS), never re-executes; status tells the user to restart it.
//!
//! The rotator records the path it tracks in `rotator.json` (`follows`).
//! `status` promises a switch only when that path is the link it compares
//! with. A failed exec ends following for the life of the process and
//! removes the claim from the record, so status stops promising a switch
//! the rotator has given up on.
//!
//! Transitions: `Stay` (same image, nothing tracked, no `/proc`, or a stop
//! requested); `Unusable` (the tracked path is missing or not an executable
//! file: log once, keep running); `Defer` (replaced, but a read or token
//! refresh is in flight: wait for the next natural cycle); `Reexec`
//! (replaced and quiet: log, check the stop flag again, exec).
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
//!   a stale pid file. That gap is the new image's start-up: loading,
//!   argument parsing and settings resolution. `profile rotate watch` is
//!   exempt from the start-up self-heal, so the gap never includes a wait
//!   for the install lock or an install (an install switches the link
//!   before it writes the version stamp).
//! - I8: when the exec fails, the failure is logged once, the rotator stops
//!   following (no retry, not even for a later install), the follow claim
//!   is removed from `rotator.json`, and the rotator continues on its old
//!   image with SIGPIPE still ignored ([`exec`] undoes std's reset). A
//!   restart starts following again. I8 covers only an exec that fails: an
//!   exec that succeeds into a binary that rejects this argv (an older
//!   build without a flag the rotator uses) ends the rotator, because the
//!   old image is gone. Nothing restarts it; the error reaches `rotate.err`
//!   and status reports the rotator as `stale`.
//! - I9: no read and no token refresh is in flight at the exec; otherwise
//!   the exec waits for the next cycle.
//! - I10: a watch that is not `--spawned` and finds its own pid in
//!   `rotate.pid` is continuing after a re-exec: it does not take the lock,
//!   claim the pid file or rewrite the owner marker ([`claims_start`]). A
//!   new process cannot hold the pid of a running rotator, so only a pid
//!   file left by a dead rotator whose pid was reused can match by chance.

use super::cycle::Ctx;
use super::daemon::{log_line, proc_root};
use super::ledger::RotateState;
use crate::commands::profile::auto_switch::kit::read_bounded_nofollow;
use amplihack_utils::rotator_status::{RotatorBinary, rotator_binary};
use std::ffi::OsString;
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

/// The path the rotator tracks: the published link, when it is the image
/// `<proc_root>/self/exe` names. `None` when it is not (a rotator started
/// from another build), or there is no `/proc`. `argv[0]` is never tracked:
/// see the module documentation.
pub(super) fn tracked_path(home: &Path, proc_root: &Path) -> Option<PathBuf> {
    let own = identity(&proc_root.join("self").join("exe"))?;
    let link = installed_link(home);
    (identity(&link) == Some(own)).then_some(link)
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
        Some(_) if stop.load(Ordering::SeqCst) => Step::Stay,
        Some(_) if !quiet() => Step::Defer,
        Some(_) => Step::Reexec(tracked.to_path_buf()),
    }
}

/// Replaces this process with `target`, run with `argv` (`argv[0]` kept as
/// given). Returns only when the exec failed, and then with SIGPIPE handled
/// as it was before the call (I8).
///
/// std's `Command::exec` sets SIGPIPE to its default action in this process
/// just before `execvp` and does not undo that when `execvp` fails. The
/// Rust runtime starts the rotator with SIGPIPE ignored, and its usage reads
/// depend on that: a `claude` that closes its stdin early must give EPIPE,
/// not kill the rotator. So the disposition is saved before the exec and put
/// back when it returns. No read or token refresh is in flight during the
/// call (I9), so no other thread writes to a pipe in that window.
pub(super) fn exec(target: &Path, argv: &[OsString]) -> std::io::Error {
    use std::os::unix::process::CommandExt;
    let mut cmd = std::process::Command::new(target);
    if let Some((first, rest)) = argv.split_first() {
        cmd.arg0(first).args(rest);
    }
    // SAFETY: a zeroed `sigaction` is a valid out-parameter, and a null
    // `act` only reads the current SIGPIPE disposition.
    let mut before: libc::sigaction = unsafe { std::mem::zeroed() };
    let saved = unsafe { libc::sigaction(libc::SIGPIPE, std::ptr::null(), &mut before) } == 0;
    let e = cmd.exec();
    // SAFETY: `before` was filled by the read above; when that read failed,
    // ignoring SIGPIPE is the disposition the Rust runtime installs at start.
    unsafe {
        if saved {
            libc::sigaction(libc::SIGPIPE, &before, std::ptr::null_mut());
        } else {
            libc::signal(libc::SIGPIPE, libc::SIG_IGN);
        }
    }
    e
}

/// Whether a `watch` takes the lock, claims `rotate.pid` and writes the
/// owner marker: only when it is not `--spawned` and is not continuing
/// after a re-exec (I10).
pub(super) fn claims_start(spawned: bool, rs: &RotateState) -> bool {
    !spawned && !holds_own_pid(rs)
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
    /// This process's pid, whose record a failed exec updates.
    pid: u32,
    noted: Option<Step>,
}

impl Follow {
    pub(super) fn start(home: &Path) -> Self {
        let proc_root = proc_root();
        let tracked = tracked_path(home, &proc_root);
        let argv = std::env::args_os().collect();
        Self::new(tracked, proc_root, argv, std::process::id())
    }

    pub(super) fn new(
        tracked: Option<PathBuf>,
        proc_root: PathBuf,
        argv: Vec<OsString>,
        pid: u32,
    ) -> Self {
        Self {
            tracked,
            proc_root,
            argv,
            pid,
            noted: None,
        }
    }

    /// The path this rotator re-executes when its binary is replaced, for
    /// `rotator.json`; `None` when it never re-executes, including after a
    /// failed exec (I8).
    pub(super) fn tracked(&self) -> Option<&Path> {
        self.tracked.as_deref()
    }

    /// The check at the top of each watch cycle, after the stop check.
    pub(super) fn at_cycle_start(&mut self, ctx: &Ctx, stop: &AtomicBool, rs: &RotateState) {
        self.cycle_start(|| quiet(ctx), stop, rs, exec);
    }

    /// [`Self::at_cycle_start`] with the in-flight check and the exec
    /// injected. `exec` returns only when the exec failed.
    pub(super) fn cycle_start(
        &mut self,
        quiet: impl FnOnce() -> bool,
        stop: &AtomicBool,
        rs: &RotateState,
        exec: impl FnOnce(&Path, &[OsString]) -> std::io::Error,
    ) {
        let step = decide(self.tracked.as_deref(), &self.proc_root, quiet, stop);
        let Step::Reexec(target) = step else {
            if step != Step::Stay && self.noted.as_ref() != Some(&step) {
                log_line(rs, note(&step));
            }
            self.noted = (step != Step::Stay).then_some(step);
            return;
        };
        let shown = target.display();
        log_line(
            rs,
            &format!("follow: the installed binary changed; re-executing {shown}"),
        );
        if stop.load(Ordering::SeqCst) {
            return;
        }
        let e = exec(&target, &self.argv);
        self.tracked = None;
        log_line(
            rs,
            &format!("follow: re-exec failed ({e}); this rotator keeps its binary"),
        );
        if let Err(e) = super::self_record::stop_following(rs, self.pid) {
            log_line(rs, &format!("skip: rotator record not updated ({e})"));
        }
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

/// The `binary:` line of `rotate status`, as a state; [`std::fmt::Display`]
/// gives the text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum BinaryLine {
    NotRunning,
    Current,
    /// Replaced, and no executable binary is at the published link.
    NoInstalled {
        pid: u32,
        link: Option<PathBuf>,
    },
    /// Replaced, and the rotator follows the link: it switches by itself.
    Switches(u32),
    /// Replaced, and the rotator does not follow the link: restart it.
    Restart(u32),
    /// No `/proc` to compare with (macOS).
    Unknown,
}

impl std::fmt::Display for BinaryLine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotRunning => f.write_str("binary: -"),
            Self::Current => f.write_str("binary: current"),
            Self::NoInstalled { pid, link } => {
                let shown = link
                    .as_ref()
                    .map_or("~/.local/bin/amplihack".into(), |p| p.display().to_string());
                write!(
                    f,
                    "binary: replaced; there is no executable installed binary at {shown}; \
                     the rotator (pid {pid}) keeps its binary"
                )
            }
            Self::Switches(pid) => write!(
                f,
                "binary: replaced; the rotator (pid {pid}) switches to the installed binary at its next cycle"
            ),
            Self::Restart(pid) => write!(
                f,
                "binary: replaced; the rotator (pid {pid}) runs another binary and does not switch \
                 by itself; restart it: {RESTART}"
            ),
            Self::Unknown => write!(
                f,
                "binary: unknown; this host has no /proc to compare the rotator's binary with; \
                 after an install or update, restart it: {RESTART}"
            ),
        }
    }
}

/// The `binary:` line of `rotate status`. The installed binary is the
/// published link, and only when it is executable; there is no fallback to
/// the binary running `status`, so a missing link reads as replaced.
pub(super) fn status_line(rs: &RotateState, home: Option<&Path>, proc_root: &Path) -> BinaryLine {
    let link = home.map(installed_link);
    let installed = link.as_deref().filter(|p| usable(p).is_some());
    match rotator_binary(&rs.pid, proc_root, installed) {
        RotatorBinary::NotRunning => BinaryLine::NotRunning,
        RotatorBinary::Current => BinaryLine::Current,
        RotatorBinary::Replaced(pid) => match installed {
            None => BinaryLine::NoInstalled { pid, link },
            Some(p) if super::self_record::follows_install(rs, pid, p) => BinaryLine::Switches(pid),
            Some(_) => BinaryLine::Restart(pid),
        },
        RotatorBinary::Unknown => BinaryLine::Unknown,
    }
}

#[cfg(test)]
#[path = "tests_issue_2339.rs"]
mod tests;
#[cfg(test)]
#[path = "tests_issue_2339_cycle.rs"]
mod tests_cycle;
#[cfg(test)]
#[path = "tests_issue_2339_exec.rs"]
mod tests_exec;
