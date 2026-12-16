//! Issue #2095: a test-spawned rotator ends with the test process that
//! started it. Production never arms this; it changes nothing outside tests.
//!
//! Why test rotators leaked, and the options that were rejected, are in
//! `docs/concepts/test-rotator-lifetime.md`.
//!
//! # The mechanism
//!
//! The harness creates a pipe, keeps the write end (close-on-exec) and lets
//! only the child it starts inherit the read end, naming its number in
//! [`LIFETIME_FD_ENV`]. `spawn` passes that fd and variable on to the
//! watcher, and `wake::Waker::arm` calls [`arm`] with the write end of the
//! watch loop's stop pipe. A thread blocks on the read end; when the test
//! process ends for any reason the kernel closes the write end, the read
//! returns end of file, and the thread sets the watcher's existing stop flag
//! and then writes one byte to the stop pipe, in the same order as a signal.
//! The `Waker` wait therefore ends at once, and the watcher leaves by its
//! SIGTERM path: probes are cancelled, refreshes finish and the pid file is
//! removed. No timer or polling loop is involved.
//!
//! The `start` CLI keeps its inherited, non-close-on-exec read end, and its
//! children may inherit it. That is harmless: a read end cannot delay end of
//! file. Do not "fix" it by passing the write end instead, which would keep
//! the pipe open after the test died.
//!
//! The module prints and logs nothing, so the rotate log grammar is
//! unchanged and an unarmed watcher behaves exactly as before.

use std::ffi::OsStr;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{FromRawFd, RawFd};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::thread::{self, JoinHandle};

/// Names the inherited read end of the test's lifetime pipe. It must not
/// start with `AMPLIHACK_ROTATE`, or `spawn` would strip it.
pub(super) const LIFETIME_FD_ENV: &str = "AMPLIHACK_TEST_ROTATOR_LIFETIME_FD";

/// Set to `1` by the test harness only; production never sets it.
pub(super) const TEST_GUARD_ENV: &str = "AMPLIHACK_TEST_HOME_GUARD";

/// The read end [`arm`] armed, or -1. Issue #2339: a re-exec passes it on.
static ARMED: AtomicI32 = AtomicI32::new(-1);

/// Returns the fd to watch when every arming condition holds: the variable
/// is UTF-8 that parses, untrimmed, as an `i32` of at least 3; the guard is
/// exactly `"1"`; and `inherited_fifo(fd)` is true. The predicate is not
/// called unless the variable and the guard pass.
pub(super) fn armed_fd(
    var: Option<&OsStr>,
    guard: Option<&OsStr>,
    inherited_fifo: impl FnOnce(RawFd) -> bool,
) -> Option<RawFd> {
    let fd: RawFd = var?.to_str()?.parse().ok()?;
    if fd < 3 || guard? != OsStr::new("1") {
        return None;
    }
    inherited_fifo(fd).then_some(fd)
}

/// True only for an open FIFO whose `FD_CLOEXEC` flag is clear. A pipe this
/// process opened through std is close-on-exec, so this tells an fd inherited
/// across `execve` apart from one that merely reuses the same number.
pub(super) fn inherited_fifo(fd: RawFd) -> bool {
    let mut st = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: fstat writes into `st` and does nothing else; a closed or
    // negative fd returns -1 with EBADF.
    if unsafe { libc::fstat(fd, st.as_mut_ptr()) } != 0 {
        return false;
    }
    // SAFETY: fstat returned 0, so it filled `st`.
    let mode = unsafe { st.assume_init() }.st_mode;
    if mode & libc::S_IFMT != libc::S_IFIFO {
        return false;
    }
    cloexec_clear(fd)
}

fn cloexec_clear(fd: RawFd) -> bool {
    // SAFETY: F_GETFD only reads the descriptor flags.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
    flags != -1 && flags & libc::FD_CLOEXEC == 0
}

/// Arms the lifetime pipe when this watcher was started by the test harness.
/// `wake` is the write end of the `Waker`'s stop pipe, or `None` where the
/// waker has no intake and its interval wait reads `stop` itself.
/// On any failure it returns silently and the watcher runs as it does today.
pub(super) fn arm<W: Write + Send + 'static>(stop: &Arc<AtomicBool>, wake: Option<W>) {
    let var = std::env::var_os(LIFETIME_FD_ENV);
    let guard = std::env::var_os(TEST_GUARD_ENV);
    let Some(fd) = armed_fd(var.as_deref(), guard.as_deref(), inherited_fifo) else {
        return;
    };
    // Probe children must not hold the read end.
    // SAFETY: F_SETFD only changes the descriptor flags of `fd`.
    if unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) } == -1 {
        return;
    }
    // SAFETY: `fd` was an open FIFO with FD_CLOEXEC clear at the time of the
    // check, which no fd that std or this crate opens has, so nothing else
    // owns it.
    let file = unsafe { File::from_raw_fd(fd) };
    // A thread that cannot start leaves the watcher unarmed, by design
    // silently; the harness's own stop path still applies. Dropping the
    // handle detaches the thread.
    if watch_pipe(file, Arc::clone(stop), wake).is_ok() {
        ARMED.store(fd, Ordering::SeqCst);
    }
}

/// Issue #2339: makes the armed read end inheritable just before a re-exec,
/// so the new image finds it as [`inherited_fifo`] expects and arms it
/// again: a watch the harness started stays tied to its test. Returns the
/// fd, for [`close_on_exec`] when the exec failed; `None` when unarmed.
pub(super) fn inherit_across_exec() -> Option<RawFd> {
    let fd = ARMED.load(Ordering::SeqCst);
    // SAFETY: F_SETFD only changes the descriptor flags of `fd`, which the
    // lifetime thread owns for the life of this image.
    (fd >= 3 && unsafe { libc::fcntl(fd, libc::F_SETFD, 0) } != -1).then_some(fd)
}

/// Makes `fd` close-on-exec again, as [`arm`] left it.
pub(super) fn close_on_exec(fd: RawFd) {
    // SAFETY: as in [`inherit_across_exec`].
    unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) };
}

fn watch_pipe<R, W>(reader: R, stop: Arc<AtomicBool>, wake: Option<W>) -> io::Result<JoinHandle<()>>
where
    R: Read + Send + 'static,
    W: Write + Send + 'static,
{
    thread::Builder::new()
        .name("rotate-lifetime".into())
        .spawn(move || {
            // `pump` sets `stop` before it closes the read end, so no
            // re-exec starts once the number may name another descriptor.
            pump(reader, &stop, wake);
            ARMED.store(-1, Ordering::SeqCst);
        })
}

/// Reads until end of file or an error other than `Interrupted`, ignoring
/// any data, then sets `stop` and writes one byte to `wake`. A failed write
/// is ignored: the stop pipe is non-blocking, and a full pipe already wakes
/// the waiter.
fn pump<R: Read, W: Write>(mut reader: R, stop: &AtomicBool, wake: Option<W>) {
    let mut buf = [0u8; 64];
    loop {
        match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    stop.store(true, Ordering::SeqCst);
    if let Some(mut w) = wake {
        let _ = w.write(&[1]);
    }
}

#[cfg(test)]
#[path = "tests_lifetime.rs"]
mod tests;
