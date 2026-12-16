//! Issue #3869: the runner's stdout, read without a time limit.
//!
//! A thread reads the pipe for as long as the runner runs, so the runner
//! never blocks on a full pipe. Once the runner has been reaped, everything
//! it wrote is already in the pipe. [`StdoutReader::finish`] then tells the
//! thread to read what the pipe holds and stop, without waiting for end of
//! file: a descendant that left the runner's process group may hold the pipe
//! open for as long as it lives, and that must not decide the run's record.
//!
//! The thread blocks in `poll()` on the pipe and on a wake pipe, with no
//! timeout. `finish` writes one byte to the wake pipe and closes its write
//! end; the thread then sets the stdout pipe non-blocking and reads until it
//! is empty or closed. The byte wakes the thread even if a child started at
//! the same moment kept a copy of the write end.

use std::io::{self, Read};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::process::ChildStdout;
use std::sync::mpsc;
use std::thread;

/// The runner's stdout, read on its own thread.
pub(super) struct StdoutReader {
    wake: Option<OwnedFd>,
    done: mpsc::Receiver<io::Result<String>>,
}

impl StdoutReader {
    /// Start reading `stdout` on a new thread.
    pub(super) fn spawn(stdout: ChildStdout) -> io::Result<Self> {
        let (wake_read, wake_write) = pipe()?;
        let (tx, done) = mpsc::channel();
        thread::spawn(move || {
            let _ = tx.send(read_until_woken(stdout, &wake_read));
        });
        Ok(Self {
            wake: Some(wake_write),
            done,
        })
    }

    /// Everything the runner wrote. Call only once the runner has been
    /// reaped: the thread then reads what the pipe holds and returns, whether
    /// or not another process still has the pipe open.
    pub(super) fn finish(mut self) -> io::Result<String> {
        if let Some(wake) = self.wake.take() {
            // SAFETY: `wake` is the open write end of the wake pipe, and the
            // buffer is one valid byte. A failed write still closes it below.
            let _ = unsafe { libc::write(wake.as_raw_fd(), b"w".as_ptr().cast(), 1) };
        }
        self.done.recv().unwrap_or_else(|_| {
            Err(io::Error::other(
                "the recipe-runner-rs stdout reader ended without a result",
            ))
        })
    }
}

/// A pipe whose ends are closed in any program a child process executes.
/// `pipe` and `fcntl` rather than `pipe2`, which macOS lacks.
fn pipe() -> io::Result<(OwnedFd, OwnedFd)> {
    let mut fds = [0 as RawFd; 2];
    // SAFETY: `fds` is a valid two-element array for pipe to fill.
    if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: pipe succeeded, so both descriptors are open and owned here.
    let ends = unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
    for fd in [ends.0.as_raw_fd(), ends.1.as_raw_fd()] {
        // SAFETY: `fd` is one of the open descriptors owned by `ends`.
        if unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) } < 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(ends)
}

fn read_until_woken(mut stdout: ChildStdout, wake: &OwnedFd) -> io::Result<String> {
    let mut bytes = Vec::new();
    let mut chunk = [0u8; 64 * 1024];
    loop {
        let mut fds = [
            libc::pollfd {
                fd: stdout.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: wake.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        // SAFETY: `fds` is a valid array of two pollfd structs. A timeout of
        // -1 waits for an event only.
        if unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) } < 0 {
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(error);
        }
        if fds[1].revents != 0 {
            drain_now(&mut stdout, &mut bytes, &mut chunk)?;
            break;
        }
        if fds[0].revents != 0 {
            match stdout.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => bytes.extend_from_slice(&chunk[..n]),
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return Err(error),
            }
        }
    }
    String::from_utf8(bytes).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

/// Read what the pipe holds now and stop at the first read that would block.
fn drain_now(stdout: &mut ChildStdout, bytes: &mut Vec<u8>, chunk: &mut [u8]) -> io::Result<()> {
    let fd = stdout.as_raw_fd();
    // SAFETY: `fd` is the open stdout pipe this function borrows.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    // SAFETY: as above; only O_NONBLOCK is added to the flags just read.
    if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
        return Err(io::Error::last_os_error());
    }
    loop {
        match stdout.read(chunk) {
            Ok(0) => return Ok(()),
            Ok(n) => bytes.extend_from_slice(&chunk[..n]),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Ok(()),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
}
