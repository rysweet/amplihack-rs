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
//! tmux allows one pipe per pane, and `pipe-pane -o` is a toggle: on a
//! pane that already has a pipe it closes that pipe and still exits 0. So
//! the watch never uses `-o` and never checks first in a separate run.
//! One `if-shell -F '#{pane_pipe}'` run ([`start_argv`]), which tmux
//! carries out as one command, prints `busy` and does nothing when the pane
//! has a pipe; otherwise it opens the hook's pipe and tags the pane with
//! the pane option [`TAG_OPTION`] set to the hook's process id. A pane
//! with a pipe of its own (the tmux-logging plugin, for one) is therefore
//! never watched: its move screens after the first are left for a person
//! and logged as such (`selection-unproven` or `confirm-unproven`).
//!
//! Ending the watch ([`close_argv`]) closes the pane's pipe only while the
//! pane still has one and still carries this hook's tag, again in one tmux
//! run, and removes the named pipe. What that cannot see: a program that
//! replaces the pane's pipe (a `pipe-pane` without `-o`) while the hook
//! watches leaves the tag in place, so that program's pipe is closed when
//! the hook ends. Under a tmux without per-pane options (before 3.0) the
//! tag cannot be set: should the run still report success, the hook never
//! closes that pipe, and it closes itself at the pane's next output once
//! the hook has gone, as `cat` then finds no reader. The hook holds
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
/// The pane option that names the hook whose pipe the pane has.
pub const TAG_OPTION: &str = "@amplihack-pane-watch";
/// What [`start_argv`]'s run prints when the pane already has a pipe.
pub const BUSY: &str = "busy";

/// Whether `path` can be put in tmux's command text and the shell command
/// tmux runs without quoting: a plain absolute path of letters, digits and
/// `/._+,:=@-`.
fn plain_path(path: &str) -> bool {
    path.starts_with('/')
        && path
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/._+,:=@-".contains(&b))
}

/// The one `tmux` run that, when `pane` has no pipe, copies its output into
/// `fifo` and tags the pane with `tag`, and otherwise prints [`BUSY`] and
/// changes nothing. `None` when the path is not [`plain_path`].
pub fn start_argv(pane: &Pane, fifo: &Path, tag: u32) -> Option<Vec<String>> {
    let path = fifo.to_str().filter(|p| plain_path(p))?;
    let id = pane.id();
    Some(vec![
        "if-shell".to_string(),
        "-F".to_string(),
        "-t".to_string(),
        id.to_string(),
        "#{pane_pipe}".to_string(),
        format!("display-message -p {BUSY}"),
        format!(
            "pipe-pane -O -t {id} \"exec cat > '{path}'\" ; set-option -p -t {id} {TAG_OPTION} {tag}"
        ),
    ])
}

/// The one `tmux` run that closes `pane`'s pipe and clears the tag, only
/// while the pane has a pipe and carries `tag`.
pub fn close_argv(pane: &Pane, tag: u32) -> Vec<String> {
    let id = pane.id();
    vec![
        "if-shell".to_string(),
        "-F".to_string(),
        "-t".to_string(),
        id.to_string(),
        format!("#{{&&:#{{pane_pipe}},#{{==:#{{{TAG_OPTION}}},{tag}}}}}"),
        format!("pipe-pane -t {id} ; set-option -pu -t {id} {TAG_OPTION}"),
    ]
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
    tag: u32,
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
        let tag = std::process::id();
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
        let argv = start_argv(pane, &fifo, tag);
        let started = match (opened, argv) {
            (Ok((read, write)), Some(argv)) => match tmux(&argv) {
                Ok(out) if out.trim_ascii().is_empty() => Ok((read, write)),
                Ok(_) => Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "the pane already has a pipe",
                )),
                Err(e) => Err(e),
            },
            (Err(e), _) => Err(e),
            (_, None) => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "the folder is not a plain path",
            )),
        };
        match started {
            Ok((read, write)) => Ok(Self {
                pane: pane.clone(),
                tag,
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
        let _ = tmux(&close_argv(&self.pane, self.tag));
        let _ = std::fs::remove_file(&self.fifo);
    }
}
