//! Issues #3850 and #3852: the draws of a proved pane as events.
//!
//! A step after the first in a login-move walk must read the screen that
//! Claude Code draws in answer to the hook's keys. The hook learns that the
//! pane has drawn from tmux itself: `pipe-pane -O` copies everything the
//! session writes to its terminal into a named pipe the hook holds open,
//! and the hook's one `poll(2)` wait wakes when bytes arrive there. The
//! bytes are read away unseen; the screen is then read with `capture-pane`
//! as before. No timer, interval or retry is involved: a pane that draws
//! nothing wakes nothing.
//!
//! The watch is refused when the pane already has a pipe (tmux allows one
//! per pane), so the hook never replaces another program's. Ending the
//! watch closes the pane's pipe and removes the named pipe. The hook holds
//! the pipe's write end as well as its read end, so a pipe that tmux
//! closes never reports a hang-up that would wake every later wait.

use super::keys::{Pane, tmux_output as tmux, valid_pane_id};
use std::ffi::CString;
use std::io;
use std::os::fd::{AsFd, BorrowedFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

/// The named pipe's name in the private resume folder, with the hook's
/// process id after it.
pub const PIPE_PREFIX: &str = "pane-draws-";

/// The `tmux` argv that prints whether `pane` already has a pipe (`1`).
pub fn piped_argv(pane: &Pane) -> Vec<String> {
    ["display-message", "-p", "-t", pane.id(), "#{pane_pipe}"]
        .into_iter()
        .map(str::to_string)
        .collect()
}

/// The `tmux` argv that copies `pane`'s output into `fifo`, opening a pipe
/// only when the pane has none (`-o`). `None` when the path cannot be
/// quoted for the shell tmux runs the command with.
pub fn pipe_argv(pane: &Pane, fifo: &Path) -> Option<Vec<String>> {
    let path = fifo.to_str().filter(|p| !p.contains('\''))?;
    Some(vec![
        "pipe-pane".to_string(),
        "-O".to_string(),
        "-o".to_string(),
        "-t".to_string(),
        pane.id().to_string(),
        format!("exec cat > '{path}'"),
    ])
}

/// The `tmux` argv that closes `pane`'s pipe.
pub fn close_argv(pane: &Pane) -> Vec<String> {
    ["pipe-pane", "-t", pane.id()]
        .into_iter()
        .map(str::to_string)
        .collect()
}

fn open(path: &CString, flags: libc::c_int) -> io::Result<OwnedFd> {
    // SAFETY: a NUL-terminated path and plain flags; the result is a new
    // descriptor or -1.
    let fd = unsafe { libc::open(path.as_ptr(), flags | libc::O_CLOEXEC | libc::O_NONBLOCK) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `fd` is a new descriptor that nothing else owns.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

/// A running watch on one pane's draws.
#[derive(Debug)]
pub struct PaneWatch {
    pane: Pane,
    fifo: PathBuf,
    read: OwnedFd,
    _write: OwnedFd,
}

impl PaneWatch {
    /// Starts the watch on the proved `pane`, with its named pipe in the
    /// private folder `dir`. Fails, and leaves nothing behind, when the pane
    /// already has a pipe or any step fails.
    pub fn start(pane: &Pane, dir: &Path) -> io::Result<Self> {
        if !valid_pane_id(pane.id()) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "bad pane id"));
        }
        if tmux(&piped_argv(pane))?.trim_ascii() != b"0" {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "the pane already has a pipe",
            ));
        }
        let fifo = dir.join(format!("{PIPE_PREFIX}{}", std::process::id()));
        match std::fs::remove_file(&fifo) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        let path = CString::new(fifo.as_os_str().as_bytes())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "NUL in path"))?;
        // SAFETY: a NUL-terminated path; mode 0600.
        if unsafe { libc::mkfifo(path.as_ptr(), 0o600) } != 0 {
            return Err(io::Error::last_os_error());
        }
        let opened =
            open(&path, libc::O_RDONLY).and_then(|read| Ok((read, open(&path, libc::O_WRONLY)?)));
        let argv = pipe_argv(pane, &fifo);
        let started = match (opened, argv) {
            (Ok((read, write)), Some(argv)) => tmux(&argv).map(|_| (read, write)),
            (Err(e), _) => Err(e),
            (_, None) => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "the folder cannot be quoted",
            )),
        };
        match started {
            Ok((read, write)) => Ok(Self {
                pane: pane.clone(),
                fifo,
                read,
                _write: write,
            }),
            Err(e) => {
                let _ = std::fs::remove_file(&fifo);
                Err(e)
            }
        }
    }

    /// The read end, readable when the pane has drawn.
    pub fn fd(&self) -> BorrowedFd<'_> {
        self.read.as_fd()
    }
}

impl Drop for PaneWatch {
    fn drop(&mut self) {
        let _ = tmux(&close_argv(&self.pane));
        let _ = std::fs::remove_file(&self.fifo);
    }
}
