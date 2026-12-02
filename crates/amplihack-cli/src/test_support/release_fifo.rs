//! A FIFO that a stand-in process blocks on and only the test can release
//! (issue #3559).
//!
//! A stand-in opens the FIFO read-write on a descriptor of its own, which
//! never blocks, and then reads from it. Every process that inherits that
//! descriptor holds the FIFO open too, and none of them finishes by itself.
//! The test never opens the FIFO for reading, so opening it for writing
//! without blocking fails with `ENXIO` exactly when no process the stand-in
//! started still holds it. That decides "the tree was stopped" from the
//! state of the processes, with no timer.
//!
//! That verdict proves something only if the stand-in got as far as
//! starting its processes. A stand-in started through
//! [`ignore_sigterm_from_exec`] cannot be stopped by the first SIGTERM
//! before its own first line has run, and one that touches
//! [`ReleaseFifo::ready_sh_word`] from its innermost process lets the test
//! check, through [`ReleaseFifo::assert_stand_in_was_set_up`], that the
//! whole tree existed.

use std::ffi::CString;
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

pub(crate) struct ReleaseFifo {
    path: PathBuf,
    ready: PathBuf,
}

/// Starts `cmd` with SIGTERM already ignored, a disposition that survives
/// `exec` and that every process it forks inherits. A shell stand-in that
/// ignored SIGTERM only through its own `trap` line could be stopped by a
/// SIGTERM that arrived before that line ran, and would then never open the
/// FIFO or fork, so the test would pass without having tested anything.
pub(crate) fn ignore_sigterm_from_exec(cmd: &mut Command) {
    use std::os::unix::process::CommandExt;
    // SAFETY: the closure runs in the forked child before `exec` and calls
    // only `signal`, which is async-signal-safe.
    unsafe {
        cmd.pre_exec(|| {
            if libc::signal(libc::SIGTERM, libc::SIG_IGN) == libc::SIG_ERR {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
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
        let ready = dir.join(format!("{name}.ready"));
        Self { path, ready }
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// The FIFO's path as one word of shell text.
    pub(crate) fn sh_word(&self) -> String {
        super::sh_quote(self.path.to_str().expect("temporary paths are UTF-8"))
    }

    /// The path the stand-in's innermost process creates once it exists.
    pub(crate) fn ready_path(&self) -> &Path {
        &self.ready
    }

    /// [`ReleaseFifo::ready_path`] as one word of shell text.
    pub(crate) fn ready_sh_word(&self) -> String {
        super::sh_quote(self.ready.to_str().expect("temporary paths are UTF-8"))
    }

    /// Asserts that the stand-in's innermost process was started, so the
    /// whole tree held the FIFO open at some point and a later
    /// [`ReleaseFifo::assert_no_holder_left`] shows that it was stopped,
    /// rather than that it never existed.
    pub(crate) fn assert_stand_in_was_set_up(&self) {
        assert!(
            self.ready.exists(),
            "the stand-in was stopped before its innermost process started, \
             so the test proved nothing about stopping a tree"
        );
    }

    /// Asserts that no process holds the FIFO open. If one does, writes one
    /// line for each of the `readers` the stand-in starts, which lets every
    /// leaked process finish, and then fails the test naming `what`.
    pub(crate) fn assert_no_holder_left(&self, readers: usize, what: &str) {
        match std::fs::OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&self.path)
        {
            Err(error) if error.raw_os_error() == Some(libc::ENXIO) => {}
            Err(error) => panic!("opening the FIFO for writing failed unexpectedly: {error}"),
            Ok(mut writer) => {
                let _ = writer.write_all(&b"\n".repeat(readers));
                drop(writer);
                panic!("{what}: a process the stand-in started still holds the FIFO open");
            }
        }
    }
}
