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
//! The caller must hold the run live (for example on a FIFO): a run that
//! never writes its record would leave this call blocked.

#![cfg(target_os = "linux")]
#![allow(dead_code)]

use std::ffi::CString;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::path::Path;

/// Returns once `<run_dir>/procs/<run_id>.json` exists.
pub fn wait_for(run_dir: &Path, run_id: &str) {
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
        let mut buf = [0u8; 4096];
        // SAFETY: `buf` is a writable buffer of the length passed, and `fd`
        // is open for the length of the call.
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
