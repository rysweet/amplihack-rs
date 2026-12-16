//! Issue #2339: the two steps that hand a running rotator to the installed
//! binary, split from `follow.rs`. [`check`] runs the installed binary once
//! as a child on the rotator's own arguments with [`CHECK_FLAG`]: it parses
//! them, resolves the settings and exits, with no cycle and no self-heal
//! (`profile rotate watch` is exempt from it). Only when that child exits
//! with status 0 does [`exec`] replace the rotator (I11). Both run the
//! resolved image, with the tracked path as `argv[0]` and the rotator's
//! root in the environment, so the root pin holds however the watch was
//! started (I3).

use super::super::lifetime;
use crate::commands::profile::store::{ProfileStore, ROOT_ENV};
use crate::commands::profile::{ProfileError, rotate_args::WatchFlags};
use std::ffi::OsString;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The hidden `watch` flag of [`check`]. A binary that does not know it
/// rejects it, and so fails the check.
pub(super) const CHECK_FLAG: &str = "--check-args";

/// `watch`, or, with [`CHECK_FLAG`], nothing: the arguments parsed and
/// the settings resolved, which is all the check asks of this binary.
pub(in crate::commands::profile::rotate) fn watch_unless_check(
    store: &ProfileStore,
    home: PathBuf,
    s: super::super::settings::Settings,
    w: &WatchFlags,
) -> Result<(), ProfileError> {
    if w.check_args {
        return Ok(());
    }
    super::super::daemon::watch(store, home, s, w.spawned, w.supervised.clone())
}

/// `image` run with `argv` and `root` pinned, `argv[0]` kept as given.
fn command(image: &Path, argv: &[OsString], root: &Path) -> Command {
    let mut cmd = Command::new(image);
    if let Some((first, rest)) = argv.split_first() {
        cmd.arg0(first).args(rest);
    }
    cmd.env(ROOT_ENV, root);
    cmd
}

/// Runs `image` once on `argv` with [`CHECK_FLAG`] and waits for it. `Err`
/// carries the reason for the log when it did not exit with status 0. Its
/// standard error is the rotator's, so a refusal reaches `rotate.err`.
pub(super) fn check(image: &Path, argv: &[OsString], root: &Path) -> Result<(), String> {
    let mut cmd = command(image, argv, root);
    cmd.arg(CHECK_FLAG)
        .stdin(Stdio::null())
        .stdout(Stdio::null());
    match cmd.status() {
        Ok(s) if s.success() => Ok(()),
        Ok(s) => Err(format!(
            "the installed binary does not accept this rotator's arguments ({s})"
        )),
        Err(e) => Err(format!("the installed binary could not be checked ({e})")),
    }
}

/// Replaces this process with `image`, run with `argv` (`argv[0]` kept as
/// given) and `root` pinned. The lifetime pipe of a test-started watch is
/// passed on. Returns only when the exec failed, and then with SIGPIPE
/// handled as before the call and the pipe close-on-exec again (I8).
///
/// std's `Command::exec` sets SIGPIPE to its default action in this process
/// just before `execvp` and does not undo that when `execvp` fails. The
/// Rust runtime starts the rotator with SIGPIPE ignored, and its usage reads
/// depend on that: a `claude` that closes its stdin early must give EPIPE,
/// not kill the rotator. So the disposition is saved before the exec and put
/// back when it returns. No read or token refresh is in flight during the
/// call (I9), so no other thread writes to a pipe in that window.
pub(in crate::commands::profile::rotate) fn exec(
    image: &Path,
    argv: &[OsString],
    root: &Path,
) -> std::io::Error {
    let mut cmd = command(image, argv, root);
    // SAFETY: a zeroed `sigaction` is a valid out-parameter, and a null
    // `act` only reads the current SIGPIPE disposition.
    let mut before: libc::sigaction = unsafe { std::mem::zeroed() };
    let saved = unsafe { libc::sigaction(libc::SIGPIPE, std::ptr::null(), &mut before) } == 0;
    let kept = lifetime::inherit_across_exec();
    let e = cmd.exec();
    if let Some(fd) = kept {
        lifetime::close_on_exec(fd);
    }
    // SAFETY: `before` was filled by the read above; when that read failed,
    // ignoring SIGPIPE is the disposition the Rust runtime installs at start.
    unsafe {
        if saved {
            libc::sigaction(libc::SIGPIPE, &before, std::ptr::null_mut());
        } else {
            libc::signal(libc::SIGPIPE, libc::SIG_IGN);
        }
    }
    e
}
