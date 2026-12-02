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

use std::ffi::CString;
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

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
