//! Issue #3939: block until a live run's process record exists, on inotify
//! events, with no sleep, poll or timer.
//!
//! `amplihack recipe run` writes `<run folder>/procs/<run id>.json` just
//! after it spawns the runner, and `recipe waiting` counts a run as live only
//! once that record exists. A runner stand-in that blocks on a FIFO at once
//! can therefore hold the test's rendezvous before the parent has written
//! the record. A test that lists live runs calls [`wait_for`] after the
//! rendezvous.
//!
//! The wait also watches a pidfd of the `recipe run` process. If that
//! process exits before the record exists (a regression that fails after it
//! spawns the runner), the call panics at once instead of blocking: no timer
//! is needed, because the exit is itself an event.

#![cfg(target_os = "linux")]
#![allow(dead_code)]

use std::ffi::CString;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::path::Path;

/// Returns once `<run_dir>/procs/<run_id>.json` exists. Panics if the
/// `recipe run` process `pid` exits first.
pub fn wait_for(run_dir: &Path, run_id: &str, pid: u32) {
    let procs = run_dir.join("procs");
    let record = procs.join(format!("{run_id}.json"));
    // SAFETY: inotify_init1 takes only flags and returns a new descriptor
    // or -1.
    let raw = unsafe { libc::inotify_init1(libc::IN_CLOEXEC) };
    assert!(
        raw >= 0,
        "inotify_init1: {}",
        std::io::Error::last_os_error()
    );
    // SAFETY: `raw` is a descriptor this call just opened and owns.
    let fd = unsafe { OwnedFd::from_raw_fd(raw) };
    // The run folder is watched first, so a `procs` folder created after
    // the check below still queues an event.
    add_watch(&fd, run_dir, libc::IN_CREATE | libc::IN_MOVED_TO);
    // Opened after the watches: an exit before this point makes the open
    // fail with ESRCH, and an exit after it makes the pidfd readable.
    let Some(pidfd) = open_pidfd(pid) else {
        assert!(
            record.is_file(),
            "recipe run (pid {pid}) exited before it wrote {}",
            record.display()
        );
        return;
    };
    let mut watching_procs = false;
    loop {
        if !watching_procs && procs.is_dir() {
            add_watch(
                &fd,
                &procs,
                libc::IN_CREATE | libc::IN_MOVED_TO | libc::IN_CLOSE_WRITE,
            );
            watching_procs = true;
        }
        // Checked after every watch is in place, so a record written in
        // between is seen here rather than missed.
        if record.is_file() {
            return;
        }
        let mut fds = [
            libc::pollfd {
                fd: fd.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: pidfd.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        // SAFETY: `fds` is a valid array of the length passed. A timeout of
        // -1 waits for an event only.
        let rc = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, -1) };
        if rc < 0 {
            let error = std::io::Error::last_os_error();
            assert_eq!(
                error.kind(),
                std::io::ErrorKind::Interrupted,
                "poll: {error}"
            );
            continue;
        }
        if fds[0].revents & libc::POLLIN != 0 {
            drain(&fd);
        }
        if fds[1].revents != 0 {
            assert!(
                record.is_file(),
                "recipe run (pid {pid}) exited before it wrote {}",
                record.display()
            );
            return;
        }
    }
}

/// A pidfd for `pid`, or `None` when the process has already gone.
fn open_pidfd(pid: u32) -> Option<OwnedFd> {
    let pid = libc::pid_t::try_from(pid).expect("a pid that fits pid_t");
    // SAFETY: pidfd_open takes a pid and flags and returns a new descriptor
    // or -1.
    let raw = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
    if raw < 0 {
        let error = std::io::Error::last_os_error();
        assert_eq!(
            error.raw_os_error(),
            Some(libc::ESRCH),
            "pidfd_open {pid}: {error}"
        );
        return None;
    }
    let raw = i32::try_from(raw).expect("a descriptor that fits i32");
    // SAFETY: `raw` is a descriptor this call just opened and owns.
    Some(unsafe { OwnedFd::from_raw_fd(raw) })
}

/// Reads the queued inotify events. The events are not parsed: the loop
/// checks the record itself after every wake.
fn drain(fd: &OwnedFd) {
    let mut buf = [0u8; 4096];
    // SAFETY: `buf` is a writable buffer of the length passed, and `fd` is
    // open for the length of the call.
    let n = unsafe { libc::read(fd.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) };
    if n < 0 {
        let error = std::io::Error::last_os_error();
        assert_eq!(
            error.kind(),
            std::io::ErrorKind::Interrupted,
            "inotify read: {error}"
        );
    }
}

fn add_watch(fd: &OwnedFd, dir: &Path, mask: u32) {
    let c = CString::new(dir.as_os_str().as_encoded_bytes()).unwrap();
    // SAFETY: `c` is a valid NUL-terminated path for the length of the call.
    let rc = unsafe { libc::inotify_add_watch(fd.as_raw_fd(), c.as_ptr(), mask) };
    assert!(
        rc >= 0,
        "inotify_add_watch {}: {}",
        dir.display(),
        std::io::Error::last_os_error()
    );
}
