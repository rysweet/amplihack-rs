//! A stand-in process tree that blocks on a FIFO only the test can release,
//! and reports to the test on a second FIFO (issue #3559).
//!
//! A stand-in opens the FIFO read-write on a descriptor of its own, which
//! never blocks, and then reads from it. Every process that holds that
//! descriptor holds the FIFO open too, and none of them finishes by itself.
//!
//! [`StandInReports::start_tree_below`] makes the stand-in's descendants
//! before the stand-in is executed: in the forked child, before `exec`, it
//! ignores SIGTERM and forks a chain of processes, each the child of the one
//! before, which block on the FIFO and write `released` to the reports FIFO
//! if their read ever returns. The deepest one acknowledges on a pipe, and
//! the child is executed only after that acknowledgement. `Command::spawn`
//! returns only once the child has been executed, so the whole tree exists
//! before the call under test starts its timeout clock, and no start-up
//! delay on a busy host can leave a process of the tree unstarted when the
//! stop runs. As every process of the tree ignores SIGTERM, the only way one
//! ends without writing `released` is a signal it cannot ignore, that is,
//! the SIGKILL of the stop under test. Once the chain is in place, `started`
//! is written to the reports. After the call under test has returned,
//! [`StandInReports::assert_tree_was_stopped`] releases any process still
//! blocked on the FIFO and then reads the reports to their end, which comes
//! when the last process holding them has exited. A missing `started` is
//! reported as a failed set-up, not as a process the stop left running. No step waits on a
//! clock, and a stop that leaves a process running makes the test fail
//! rather than hang.

use std::ffi::CString;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

pub(crate) struct ReleaseFifo {
    path: PathBuf,
}

impl ReleaseFifo {
    /// Makes a FIFO named `name` in `dir` (mode 0600).
    pub(crate) fn new(dir: &Path, name: &str) -> Self {
        let path = dir.join(name);
        let c_path = CString::new(path.as_os_str().as_bytes()).expect("no NUL in a temporary path");
        // SAFETY: `c_path` is a valid NUL-terminated string for the call.
        let made = unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) };
        assert_eq!(
            made,
            0,
            "mkfifo {}: {}",
            path.display(),
            io::Error::last_os_error()
        );
        Self { path }
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// The FIFO's path as one word of shell text.
    pub(crate) fn sh_word(&self) -> String {
        super::sh_quote(self.path.to_str().expect("temporary paths are UTF-8"))
    }

    /// Writes `lines` newlines to the FIFO if any process still holds it
    /// open, without blocking. The test never opens the FIFO for reading,
    /// so the open fails with `ENXIO` exactly when no process holds it, and
    /// the write fails with `EPIPE` when the last process that held it
    /// exited after the open (a SIGKILLed process can still be closing its
    /// descriptors). Both mean that nothing is left to release.
    pub(crate) fn release(&self, lines: usize) {
        if let Err(error) = self.try_release(lines) {
            panic!("releasing the FIFO failed unexpectedly: {error}");
        }
    }

    fn try_release(&self, lines: usize) -> io::Result<()> {
        match std::fs::OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&self.path)
        {
            Err(error) if error.raw_os_error() == Some(libc::ENXIO) => Ok(()),
            Err(error) => Err(error),
            Ok(mut writer) => match writer.write_all(&b"\n".repeat(lines)) {
                Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(()),
                written => written,
            },
        }
    }

    /// Releases `lines` lines when the guard is dropped, including when the
    /// test panics, so no process the test started is left blocked on the
    /// FIFO. Errors are ignored there: a drop during a panic must not panic.
    pub(crate) fn release_on_drop(&self, lines: usize) -> ReleaseOnDrop<'_> {
        ReleaseOnDrop { fifo: self, lines }
    }
}

/// See [`ReleaseFifo::release_on_drop`].
pub(crate) struct ReleaseOnDrop<'a> {
    fifo: &'a ReleaseFifo,
    lines: usize,
}

impl Drop for ReleaseOnDrop<'_> {
    fn drop(&mut self) {
        let _ = self.fifo.try_release(self.lines);
    }
}

/// The FIFO a stand-in's processes report on. The test holds its read end
/// from before the stand-in starts, so the stand-in's open for writing
/// never blocks, and a read of it ends once no process holds it for
/// writing.
pub(crate) struct StandInReports {
    fifo: ReleaseFifo,
    read: File,
}

impl StandInReports {
    /// Makes the reports FIFO, named `name` in `dir`, and opens its read
    /// end without blocking.
    pub(crate) fn new(dir: &Path, name: &str) -> Self {
        let fifo = ReleaseFifo::new(dir, name);
        let read = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(fifo.path())
            .expect("the reports FIFO opens for reading");
        Self { fifo, read }
    }

    pub(crate) fn path(&self) -> &Path {
        self.fifo.path()
    }

    /// The reports FIFO's path as one word of shell text.
    pub(crate) fn sh_word(&self) -> String {
        self.fifo.sh_word()
    }

    /// Makes `cmd`, before it is executed, ignore SIGTERM and fork a chain
    /// of `descendants` processes below itself, each the child of the one
    /// before. Each process of the chain blocks on `fifo` and writes
    /// `released` to these reports if its read returns. The child is
    /// executed only once the deepest process exists, so `spawn` returns
    /// with the whole chain in place, and the SIGTERM disposition passes to
    /// the executed program. Once the chain is in place, `started` is
    /// written to these reports. If the chain cannot be made, every process
    /// of it that exists is released, nothing is reported as started and
    /// `spawn` fails.
    pub(crate) fn start_tree_below(
        &self,
        cmd: &mut Command,
        fifo: &ReleaseFifo,
        descendants: usize,
    ) {
        let release =
            CString::new(fifo.path().as_os_str().as_bytes()).expect("no NUL in a temporary path");
        let reports =
            CString::new(self.path().as_os_str().as_bytes()).expect("no NUL in a temporary path");
        // SAFETY: the closure runs in the forked child before `exec` and
        // calls only async-signal-safe functions (`signal`, `open`, `pipe2`,
        // `fork`, `read`, `write`, `close`, `close_range` and `_exit`); the
        // paths were made before the fork.
        unsafe {
            cmd.pre_exec(move || {
                if libc::signal(libc::SIGTERM, libc::SIG_IGN) == libc::SIG_ERR {
                    return Err(io::Error::last_os_error());
                }
                start_chain(&release, &reports, descendants)
            });
        }
    }

    /// Call once the call under test has returned. Releases any of the
    /// stand-in's `processes` still blocked on `fifo`, waits until every
    /// one of them has exited, and then asserts, in this order, that the
    /// tree reported `started` (so a failed set-up is reported as one, not
    /// as a leak) and that no process was released, that is, that the stop
    /// ended each one. The descendants made by [`Self::start_tree_below`]
    /// existed before the call started, so this cannot pass unless the stop
    /// reached them. A tree not made by [`Self::start_tree_below`] writes
    /// `started` itself once it is in place.
    ///
    /// The release writes two lines per process: a process that was sent
    /// SIGKILL while blocked in its read can still take one line before it
    /// dies, and that must not leave a leaked process without a line.
    pub(crate) fn assert_tree_was_stopped(self, fifo: &ReleaseFifo, processes: usize, what: &str) {
        fifo.release(2 * processes);
        let Self { fifo: _, mut read } = self;
        // SAFETY: `F_SETFL` takes an integer argument. Clearing O_NONBLOCK
        // makes the read below wait for the last writer to close.
        let cleared = unsafe { libc::fcntl(read.as_raw_fd(), libc::F_SETFL, 0) };
        assert_eq!(cleared, 0, "F_SETFL: {}", io::Error::last_os_error());
        let mut reports = String::new();
        read.read_to_string(&mut reports)
            .expect("the reports FIFO can be read");
        assert!(
            reports.lines().any(|line| line == "started"),
            "{what}: the stand-in tree was never set up, so the stop was not exercised; reports: {reports:?}"
        );
        let released = reports.lines().filter(|line| *line == "released").count();
        assert_eq!(
            released, 0,
            "{what}: {released} of {processes} processes were still running after the call returned"
        );
    }
}

/// Runs in the forked child before `exec`: opens the two FIFOs, forks the
/// chain and waits for its deepest process to acknowledge. Only
/// async-signal-safe calls, and no allocation.
unsafe fn start_chain(release: &CString, reports: &CString, descendants: usize) -> io::Result<()> {
    let release = unsafe { libc::open(release.as_ptr(), libc::O_RDWR | libc::O_CLOEXEC) };
    if release < 0 {
        return Err(io::Error::last_os_error());
    }
    let reports = unsafe { libc::open(reports.as_ptr(), libc::O_WRONLY | libc::O_CLOEXEC) };
    if reports < 0 {
        return Err(io::Error::last_os_error());
    }
    let mut ack = [0 as libc::c_int; 2];
    if unsafe { libc::pipe2(ack.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let forked = unsafe { fork_chain(descendants, release, reports, ack[1]) };
    unsafe { libc::close(ack[1]) };
    // One byte from the deepest process; end of file if any process of the
    // chain failed to fork and closed its end.
    let acknowledged = forked && unsafe { read_one(ack[0]) } == 1;
    unsafe { libc::close(ack[0]) };
    // Reported only once the whole chain is in place, so a missing report
    // tells the test that the set-up failed.
    let line = b"started\n";
    let reported = acknowledged
        && unsafe { libc::write(reports, line.as_ptr().cast(), line.len()) } == line.len() as isize;
    if !reported {
        // Release whatever part of the chain exists, so nothing is left
        // blocked when `spawn` fails.
        let lines = [b'\n'; 64];
        unsafe {
            libc::write(
                release,
                lines.as_ptr().cast(),
                lines.len().min(2 * descendants + 2),
            )
        };
        return Err(io::Error::from_raw_os_error(libc::EAGAIN));
    }
    Ok(())
}

/// Forks `levels` processes, each the child of the one before. Returns in
/// the calling process only, with `false` if its own fork failed; every
/// forked process holds until released and never returns.
unsafe fn fork_chain(
    levels: usize,
    release: libc::c_int,
    reports: libc::c_int,
    ack: libc::c_int,
) -> bool {
    if levels == 0 {
        return unsafe { libc::write(ack, b"x".as_ptr().cast(), 1) } == 1;
    }
    let mut level = 0;
    loop {
        let pid = unsafe { libc::fork() };
        if pid < 0 {
            if level == 0 {
                return false;
            }
            unsafe { libc::_exit(1) };
        }
        if pid > 0 {
            if level == 0 {
                return true;
            }
            unsafe { hold(release, reports, ack) };
        }
        // The new process. Close every descriptor it inherited but its
        // standard streams and the three it uses, among them the pipe on
        // which `spawn` waits for the child's `exec`: the chain never
        // executes, so it would otherwise keep `spawn` waiting.
        unsafe { close_all_but([release, reports, ack]) };
        level += 1;
        if level == levels {
            if unsafe { libc::write(ack, b"x".as_ptr().cast(), 1) } != 1 {
                unsafe { libc::_exit(1) };
            }
            unsafe { hold(release, reports, ack) };
        }
    }
}

/// Blocks on the release FIFO, writes `released` if the read returns, and
/// exits.
unsafe fn hold(release: libc::c_int, reports: libc::c_int, ack: libc::c_int) -> ! {
    unsafe { libc::close(ack) };
    unsafe { read_one(release) };
    let line = b"released\n";
    unsafe { libc::write(reports, line.as_ptr().cast(), line.len()) };
    unsafe { libc::_exit(0) }
}

/// Reads one byte, retrying on `EINTR`; returns what `read` returned.
unsafe fn read_one(fd: libc::c_int) -> isize {
    let mut byte = 0u8;
    loop {
        let read = unsafe { libc::read(fd, (&raw mut byte).cast(), 1) };
        if read < 0 && unsafe { *libc::__errno_location() } == libc::EINTR {
            continue;
        }
        return read;
    }
}

/// Closes every descriptor from 3 up except `keep`.
unsafe fn close_all_but(mut keep: [libc::c_int; 3]) {
    keep.sort_unstable();
    let mut first: libc::c_uint = 3;
    for fd in keep {
        let fd = fd as libc::c_uint;
        if fd > first {
            unsafe { close_range(first, fd - 1) };
        }
        first = first.max(fd + 1);
    }
    unsafe { close_range(first, libc::c_uint::MAX) };
}

/// `close_range(2)`, or a loop of `close` on a kernel without it.
unsafe fn close_range(first: libc::c_uint, last: libc::c_uint) {
    if unsafe { libc::syscall(libc::SYS_close_range, first, last, 0) } == 0 {
        return;
    }
    for fd in first..=last.min(65_535) {
        unsafe { libc::close(fd as libc::c_int) };
    }
}
