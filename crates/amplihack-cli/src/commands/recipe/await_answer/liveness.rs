//! Issue #3931: whether an attempt of a run is alive.
//!
//! Every live `recipe run` holds an exclusive `flock` on
//! `recovery/owner.lock` in its run folder from admission until its process
//! exits. A paused attempt writes `ended_at` and `paused` to `run.json`
//! before it exits, so `run.json` alone can say a run is over while its
//! process still holds the lock. The lock is therefore probed first, without
//! blocking: a held lock, or a probe that cannot tell, is a live attempt.

use std::path::Path;

use crate::commands::cleanup::run_dir::{RunReport, live_pid_start_ticks};

/// The lock a live `recipe run` holds in its run folder.
const OWNER_LOCK: &str = "recovery/owner.lock";

/// Whether the owner lock in `run_dir` is held by another process. A
/// missing lock file is not held. Any other failure to probe it is treated
/// as held, so an unknown keeps the run alive.
fn owner_lock_held(run_dir: &Path) -> bool {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;
    let file = match std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(run_dir.join(OWNER_LOCK))
    {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return false,
        Err(_) => return true,
    };
    // SAFETY: flock acts on the live descriptor `file` owns. The probe's
    // lock, when taken, is released when `file` is dropped below.
    let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    rc != 0
}

/// Whether an attempt of the run in `run_dir` is alive: the owner lock is
/// held, a process record names a runner with its recorded start ticks, or
/// an unfinished `run.json` names a process that has them. Where `/proc`
/// cannot tell, an unfinished `run.json` with a pid is alive.
pub(crate) fn attempt_alive(run_dir: &Path) -> bool {
    if owner_lock_held(run_dir) {
        return true;
    }
    if super::super::live_runs::is_live(run_dir, None) {
        return true;
    }
    let Ok(report) = RunReport::read(run_dir) else {
        return false;
    };
    if report.ended_at.is_some() || report.pid == 0 {
        return false;
    }
    if !Path::new("/proc/self/stat").exists() {
        return true;
    }
    report.pid_start_ticks.is_some() && live_pid_start_ticks(report.pid) == report.pid_start_ticks
}
