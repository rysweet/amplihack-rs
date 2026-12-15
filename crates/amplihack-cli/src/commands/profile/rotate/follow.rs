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
//! (replaced and quiet: run the installed binary once to check that it
//! accepts this rotator's arguments, then log, check the stop flag again,
//! exec).
//!
//! Invariants:
//! - I1: re-exec happens only at the top of the watch loop, with no state
//!   lock held and no swap or journal write in progress.
//! - I2: the pid stays the same (`execve`), so `rotate.pid`, the owner
//!   marker and a systemd unit's main pid stay valid, and no second rotator
//!   can start.
//! - I3: the argv is the same, `--spawned` and `--supervised` included,
//!   with the tracked path as `argv[0]`. The environment and working
//!   directory are inherited, and the root this rotator runs on is set in
//!   the environment, so the root pin stays however the watch was started.
//! - I4: the ledger and swap records on disk are untouched; in-memory state
//!   is lost only as in a manual restart.
//! - I5: the target is the tracked stable path, never `/proc/self/exe`,
//!   resolved once, so the check and the exec run the same file. It is
//!   used only when it is an executable regular file of this user that
//!   other users cannot write. The rotator reads only its own image, at
//!   the host's `/proc/self/exe`, never the process table or the test
//!   process-table variable.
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
//!   restart starts following again.
//! - I9: no read and no token refresh is in flight at the exec; otherwise
//!   the exec waits for the next cycle. A read dropped as stale counts
//!   until its thread ends, since it may still start a refresh.
//! - I10: a watch that is not `--spawned` and finds its own pid in
//!   `rotate.pid` is continuing after a re-exec: it does not take the lock,
//!   claim the pid file or rewrite the owner marker ([`claims_start`]). A
//!   new process cannot hold the pid of a running rotator, so only a pid
//!   file left by a dead rotator whose pid was reused can match by chance.
//! - I11: the exec happens only after the installed binary, run once as a
//!   child on the same arguments with `--check-args`, exited with status 0:
//!   it parsed them and resolved its settings, with no cycle. Any other
//!   result (a binary that rejects a flag this rotator uses, or does not
//!   know `--check-args`) is handled as a failed exec (I8), so the rotator
//!   keeps running on its old image. A binary that passes the check and
//!   then fails at a later start-up step still ends the rotator.

use super::cycle::Ctx;
use super::daemon::log_line;
use super::ledger::RotateState;
use crate::commands::profile::auto_switch::kit::read_bounded_nofollow;
use amplihack_utils::rotator_status::{DaemonState, RotatorBinary, rotator_binary_in};
use handover::exec;
pub(super) use handover::watch_unless_check;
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

/// Device and inode of `p` when it is an executable regular file of this
/// user that other users cannot write (I5), by the state files' rule.
fn usable(p: &Path) -> Option<Id> {
    let m = std::fs::metadata(p).ok()?;
    let ok = m.is_file() && m.mode() & 0o111 != 0 && super::ledger::trusted(&m);
    ok.then(|| (m.dev(), m.ino()))
}

/// The rotator's own image, the one process-table entry it reads (I5).
const OWN_IMAGE: &str = "/proc/self/exe";

/// The published link for `home`: `~/.local/bin/amplihack`.
pub(super) fn installed_link(home: &Path) -> PathBuf {
    crate::path_conflicts::preferred_user_bin(home).join("amplihack")
}

/// The path the rotator tracks: the published link, when it is the image
/// `own` (the rotator's `/proc/self/exe`) names. `None` when it is not (a
/// rotator started from another build), or there is no `/proc`. `argv[0]`
/// is never tracked: see the module documentation.
pub(super) fn tracked_path(home: &Path, own: &Path) -> Option<PathBuf> {
    let own = identity(own)?;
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
    own: &Path,
    quiet: impl FnOnce() -> bool,
    stop: &AtomicBool,
) -> Step {
    let Some(tracked) = tracked else {
        return Step::Stay;
    };
    let Some(own) = identity(own) else {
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
    /// This process's own image: [`OWN_IMAGE`], or a fake one in tests.
    own: PathBuf,
    /// The root this rotator runs on, pinned for the new image (I3).
    root: PathBuf,
    argv: Vec<OsString>,
    /// This process's pid, whose record a failed exec updates.
    pid: u32,
    noted: Option<Step>,
}

impl Follow {
    pub(super) fn start(home: &Path, root: &Path) -> Self {
        let own = PathBuf::from(OWN_IMAGE);
        let tracked = tracked_path(home, &own);
        let argv = std::env::args_os().collect();
        Self::new(tracked, own, root, argv, std::process::id())
    }

    pub(super) fn new(
        tracked: Option<PathBuf>,
        own: PathBuf,
        root: &Path,
        argv: Vec<OsString>,
        pid: u32,
    ) -> Self {
        Self {
            tracked,
            own,
            root: root.to_path_buf(),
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
        let root = self.root.clone();
        let check = |image: &Path, argv: &[OsString]| handover::check(image, argv, &root);
        let exec = |image: &Path, argv: &[OsString]| exec(image, argv, &root);
        self.cycle_start(|| quiet(ctx), stop, rs, check, exec);
    }

    /// [`Self::at_cycle_start`] with the in-flight check, the check of the
    /// installed binary and the exec injected. `exec` returns only when the
    /// exec failed. Both get the resolved image and the argv to run.
    pub(super) fn cycle_start(
        &mut self,
        quiet: impl FnOnce() -> bool,
        stop: &AtomicBool,
        rs: &RotateState,
        check: impl FnOnce(&Path, &[OsString]) -> Result<(), String>,
        exec: impl FnOnce(&Path, &[OsString]) -> std::io::Error,
    ) {
        let step = decide(self.tracked.as_deref(), &self.own, quiet, stop);
        let Step::Reexec(target) = step else {
            if step != Step::Stay && self.noted.as_ref() != Some(&step) {
                log_line(rs, note(&step));
            }
            self.noted = (step != Step::Stay).then_some(step);
            return;
        };
        // I3: the tracked path is `argv[0]`; I5: one resolution of it.
        let mut argv = self.argv.clone();
        if let Some(first) = argv.first_mut() {
            *first = target.clone().into_os_string();
        }
        let failure = match target.canonicalize() {
            Err(e) => format!("the installed binary could not be resolved ({e})"),
            Ok(image) => match check(&image, &argv) {
                Err(why) => why,
                Ok(()) => {
                    let shown = target.display();
                    let line =
                        format!("follow: the installed binary changed; re-executing {shown}");
                    log_line(rs, &line);
                    if stop.load(Ordering::SeqCst) {
                        return;
                    }
                    format!("re-exec failed ({})", exec(&image, &argv))
                }
            },
        };
        self.tracked = None;
        log_line(
            rs,
            &format!("follow: {failure}; this rotator keeps its binary"),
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
/// gives the text. Each word is true of its case: `replaced` only for a
/// rotator that tracked the link and saw it change, `differs` for one that
/// runs another binary for any reason, `none installed` when there is no
/// executable binary to compare with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum BinaryLine {
    NotRunning,
    Current,
    /// No executable binary is at the published link.
    NoInstalled {
        pid: u32,
        link: Option<PathBuf>,
    },
    /// Replaced, and the rotator follows the link: it switches by itself.
    Switches(u32),
    /// Another binary, and the rotator does not follow the link (started
    /// from another build, or its check or exec failed): restart it.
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
                    "binary: none installed; there is no executable binary at {shown}; \
                     the rotator (pid {pid}) keeps its binary"
                )
            }
            Self::Switches(pid) => write!(
                f,
                "binary: replaced; the rotator (pid {pid}) switches to the installed binary at its next cycle"
            ),
            Self::Restart(pid) => write!(
                f,
                "binary: differs; the rotator (pid {pid}) runs another binary than the installed one \
                 and does not switch by itself; restart it: {RESTART}"
            ),
            Self::Unknown => write!(
                f,
                "binary: unknown; this host has no /proc to compare the rotator's binary with; \
                 after an install or update, restart it: {RESTART}"
            ),
        }
    }
}

/// The `binary:` line of `rotate status` for the `state` that `status`
/// found, so it agrees with the `rotate:` and `pid:` lines. The installed
/// binary is the published link, and only when it is executable; there is
/// no fallback to the binary running `status`.
pub(super) fn status_line(
    state: DaemonState,
    rs: &RotateState,
    home: Option<&Path>,
    proc_root: &Path,
) -> BinaryLine {
    let link = home.map(installed_link);
    let installed = link.as_deref().filter(|p| usable(p).is_some());
    match rotator_binary_in(state, proc_root, installed) {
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

#[path = "handover.rs"]
mod handover;

#[cfg(test)]
#[path = "tests_issue_2339.rs"]
mod tests;
#[cfg(test)]
#[path = "tests_issue_2339_cycle.rs"]
mod tests_cycle;
#[cfg(test)]
#[path = "tests_issue_2339_exec.rs"]
mod tests_exec;
