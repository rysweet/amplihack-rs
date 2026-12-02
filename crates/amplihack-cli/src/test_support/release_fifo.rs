//! A stand-in process tree that blocks on a FIFO only the test can release,
//! and reports to the test on a second FIFO (issue #3559).
//!
//! A stand-in opens the FIFO read-write on a descriptor of its own, which
//! never blocks, and then reads from it. Every process that inherits that
//! descriptor holds the FIFO open too, and none of them finishes by itself.
//!
//! Each process of the stand-in also writes `ready` to a second FIFO, the
//! [`StandInReports`], once it exists, and `released` if its read of the
//! first FIFO ever returns. The stand-in opens the reports FIFO for writing
//! on a descriptor of its own, which every process it forks inherits.
//! The stand-in is started with SIGTERM ignored, so the only way one of its
//! processes ends without writing `released` is a signal it cannot ignore,
//! that is, the SIGKILL of the stop under test. After the call under test
//! has returned, [`StandInReports::assert_tree_was_stopped`] releases any
//! process still blocked on the FIFO and then reads the reports to their
//! end, which comes when the last process holding them has exited. No step waits
//! on a clock, and a stop that leaves a process running makes the test fail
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
    /// so the open fails with `ENXIO` exactly when no process holds it.
    fn release(&self, lines: usize) {
        match std::fs::OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&self.path)
        {
            Err(error) if error.raw_os_error() == Some(libc::ENXIO) => {}
            Err(error) => panic!("opening the FIFO for writing failed unexpectedly: {error}"),
            Ok(mut writer) => writer
                .write_all(&b"\n".repeat(lines))
                .expect("the FIFO has room for the release lines"),
        }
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

    /// Makes `cmd` start with SIGTERM ignored. The disposition survives
    /// `exec` and passes to every process the stand-in forks, so no SIGTERM
    /// can end a process of the stand-in at any point, even before its
    /// first line has run.
    pub(crate) fn pass_to(&self, cmd: &mut Command) {
        // SAFETY: the closure runs in the forked child before `exec` and
        // calls only `signal`, which is async-signal-safe.
        unsafe {
            cmd.pre_exec(|| {
                if libc::signal(libc::SIGTERM, libc::SIG_IGN) == libc::SIG_ERR {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }

    /// Call once the call under test has returned. Releases any of the
    /// stand-in's `processes` still blocked on `fifo`, waits until every
    /// one of them has exited, and then asserts that each of them existed
    /// and that none was released, that is, that the stop ended each one.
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
        let ready = reports.lines().filter(|line| *line == "ready").count();
        let released = reports.lines().filter(|line| *line == "released").count();
        assert_eq!(
            released, 0,
            "{what}: {released} of {processes} processes were still running after the call returned"
        );
        assert_eq!(
            ready, processes,
            "{what}: {ready} of {processes} processes were started, so the test did not exercise the whole tree"
        );
    }
}
