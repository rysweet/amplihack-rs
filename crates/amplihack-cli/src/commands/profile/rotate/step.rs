//! Issue #3914: a test drives a watching rotator one cycle at a time.
//! Production never arms this; it changes nothing outside tests.
//!
//! A rotator test that let `--interval` start each cycle depended on the
//! host keeping time: on a loaded host a cycle's reads passed the cycle's
//! deadline while the test still held a probe, and the cycle ended on what
//! it had. A stepped rotator starts each cycle after the first only when
//! the test asks for one, waits for every read of each cycle, and says when
//! each cycle has ended. No timer, retry or polling loop is involved.
//!
//! # The mechanism
//!
//! The harness creates two pipes and lets only the child it starts inherit
//! one end of each: the read end of the step pipe, named by
//! [`STEP_FD_ENV`], and the write end of the done pipe, named by
//! [`DONE_FD_ENV`]. Both are checked as the lifetime pipe is
//! (`lifetime::armed_fd`): the test guard must be `1` and each fd an
//! inherited FIFO. Both are then made close-on-exec, so probes do not hold
//! them.
//!
//! [`Step::next`] replaces the wait between cycles. It writes one byte to
//! the done pipe for the cycle that has just ended, then blocks in `poll`
//! on the step pipe and the watch loop's stop pipe. One byte on the step
//! pipe starts the next cycle; a byte on the stop pipe (a signal, or the
//! lifetime pipe's end) ends the wait so the loop can leave. End of file on
//! the step pipe, or a failed wait, gives the rotator back to `--interval`.
//!
//! A rotator that names either fd but cannot arm them does not fall back to
//! `--interval`: [`Step::arm`] returns the reason, the watch loop logs it as
//! a `stop:` line and the rotator exits before its first cycle. The test is
//! blocked reading the done pipe, and only that exit gives it end of file,
//! so it panics with the log line as evidence instead of waiting forever.

use super::super::super::ledger::RotateState;
use super::super::super::lifetime::{TEST_GUARD_ENV, armed_fd, inherited_fifo};
use std::ffi::OsStr;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, RawFd};
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, Ordering};

/// Names the inherited read end of the step pipe. It must not start with
/// `AMPLIHACK_ROTATE`, or `spawn` would strip it.
pub(super) const STEP_FD_ENV: &str = "AMPLIHACK_TEST_ROTATOR_STEP_FD";

/// Names the inherited write end of the done pipe.
pub(super) const DONE_FD_ENV: &str = "AMPLIHACK_TEST_ROTATOR_DONE_FD";

impl super::Waker {
    /// Whether a test steps this rotator: each wait is for its step, and
    /// each cycle waits for every read, as an `--interval` cycle reads.
    ///
    /// A test that named step pipes that could not be armed is blocked on
    /// the done pipe. Running on `--interval` would never write to it, so
    /// this logs why as a `stop:` line and sets `stop`: the rotator leaves
    /// before its first cycle and the test reads end of file.
    pub fn start_steps(&self, rs: &RotateState, stop: &AtomicBool) -> bool {
        match &self.step {
            Ok(step) => step.is_some(),
            Err(why) => {
                super::super::log_line(rs, &format!("stop: test step pipes not armed: {why}"));
                stop.store(true, Ordering::SeqCst);
                false
            }
        }
    }
}

/// The two pipes of a stepped rotator.
pub(super) struct Step {
    trigger: File,
    done: File,
}

/// What ended a wait for the next step.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Next {
    /// The test asked for a cycle.
    Cycle,
    /// The stop flag is set, or the stop pipe has a byte.
    Stop,
    /// The step pipe ended or failed: wait on `--interval` from now on.
    Unarmed,
}

impl Step {
    /// The step pipes when every arming condition holds for both fds.
    ///
    /// `Ok(None)` when neither variable is set: the rotator was not asked to
    /// be stepped and runs exactly as it does without them. `Err` with the
    /// reason when either variable is set but arming fails; the caller must
    /// then end the rotator rather than run it on `--interval`, because the
    /// test is blocked reading the done pipe and only the rotator's exit
    /// gives it end of file (and so a panic with evidence) instead of a
    /// wait with no bound.
    pub(super) fn arm() -> Result<Option<Self>, String> {
        let step = std::env::var_os(STEP_FD_ENV);
        let done = std::env::var_os(DONE_FD_ENV);
        let guard = std::env::var_os(TEST_GUARD_ENV);
        arm_with(
            step.as_deref(),
            done.as_deref(),
            guard.as_deref(),
            inherited_fifo,
        )
    }

    /// Says the last cycle has ended, then waits for the test to ask for
    /// the next one or for a stop. `interrupt` is the stop pipe's read end;
    /// without one, a signal still ends `poll` with `EINTR`.
    pub(super) fn next(&mut self, interrupt: Option<&UnixStream>, stop: &AtomicBool) -> Next {
        // A failed write is ignored: a test that has stopped reading is no
        // longer waiting, and Rust ignores SIGPIPE, so this cannot kill us.
        let _ = self.done.write(&[1]);
        let stop_fd = interrupt.map_or(-1, AsRawFd::as_raw_fd);
        loop {
            if stop.load(Ordering::SeqCst) {
                return Next::Stop;
            }
            match wait_readable(self.trigger.as_raw_fd(), stop_fd) {
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => return Next::Unarmed,
                Ok(false) => return Next::Stop,
                Ok(true) => {}
            }
            let mut byte = [0u8; 1];
            return match self.trigger.read(&mut byte) {
                Ok(1) => Next::Cycle,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                _ => Next::Unarmed,
            };
        }
    }
}

/// [`Step::arm`] on the variables and fd check given, so each refusal can
/// be tested without setting a process-wide environment variable.
fn arm_with(
    step: Option<&OsStr>,
    done: Option<&OsStr>,
    guard: Option<&OsStr>,
    inherited: impl Fn(RawFd) -> bool,
) -> Result<Option<Step>, String> {
    if step.is_none() && done.is_none() {
        return Ok(None);
    }
    let fd = |name: &str, var: Option<&OsStr>| {
        armed_fd(var, guard, &inherited).ok_or_else(|| {
            format!(
                "{name}={} is not an inherited pipe fd of 3 or more with {TEST_GUARD_ENV}=1",
                var.map_or("(unset)".into(), OsStr::to_string_lossy)
            )
        })
    };
    let (trigger, done) = (fd(STEP_FD_ENV, step)?, fd(DONE_FD_ENV, done)?);
    if trigger == done {
        return Err(format!(
            "{STEP_FD_ENV} and {DONE_FD_ENV} both name fd {trigger}"
        ));
    }
    for fd in [trigger, done] {
        if !close_on_exec(fd) {
            let e = io::Error::last_os_error();
            return Err(format!("fd {fd} could not be made close-on-exec ({e})"));
        }
    }
    // SAFETY: each fd was an open FIFO with FD_CLOEXEC clear when it was
    // checked, which no fd that std or this crate opens has, so nothing
    // else owns it; the two are distinct.
    let (trigger, done) = unsafe { (File::from_raw_fd(trigger), File::from_raw_fd(done)) };
    Ok(Some(Step { trigger, done }))
}

/// Blocks until `trigger` or `stop` is readable or hung up. `Ok(true)` when
/// `trigger` is, so a read on it will not block; `Ok(false)` when only
/// `stop` is. A negative `stop` is ignored by `poll`.
fn wait_readable(trigger: RawFd, stop: RawFd) -> io::Result<bool> {
    let ready = libc::POLLIN | libc::POLLHUP | libc::POLLERR;
    let mut fds = [
        libc::pollfd {
            fd: trigger,
            events: libc::POLLIN,
            revents: 0,
        },
        libc::pollfd {
            fd: stop,
            events: libc::POLLIN,
            revents: 0,
        },
    ];
    // SAFETY: `fds` is a valid array of two pollfd for the length passed.
    if unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(fds[0].revents & ready != 0)
}

fn close_on_exec(fd: RawFd) -> bool {
    // SAFETY: F_SETFD only changes the descriptor flags of `fd`.
    unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) != -1 }
}

#[cfg(test)]
#[path = "tests_step.rs"]
mod tests;
