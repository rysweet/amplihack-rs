//! Issue #3392: the one program the `limit-resume` hook starts besides
//! `tmux`. A limit stop on the rotator's live login, in a session on
//! `~/.claude`, is handed to `amplihack profile note-limit`, which records
//! it with the writer recipe and agent steps use, so the rotator moves at
//! once instead of at its next reading. It lives outside `limit_resume/`,
//! whose sources start only `tmux` (see `limit_resume_source_scan.rs`).
//!
//! The argv is fixed ([`NOTE_LIMIT_ARGS`], shared with the CLI), no shell
//! runs, and the stop text goes on standard input only, from an unlinked
//! file the child reads at its own pace. The command starts in its own
//! process group and the hook does not wait for it: a command that never
//! ends cannot hold the resume back, so no time limit is needed. The hook
//! knows only whether the command started. The command writes its own
//! outcome in the rotate log, beside the rotator's other lines. A thread
//! reaps the child when it exits; if the hook exits first, the child is
//! reparented and goes on.

use crate::limit_resume;
use amplihack_utils::rotator_status::note_limit::NOTE_LIMIT_ARGS;
use std::io::{Seek, Write};
use std::path::Path;
use std::process::Child;

/// Issue #3392: starts `amplihack profile note-limit -- <login>` under
/// `root` with `stop` on its standard input, and returns without waiting
/// for it. `Err` is [`limit_resume::NOTE_NOT_STARTED`].
pub(crate) fn note(root: &Path, login: &str, stop: &str) -> Result<(), &'static str> {
    let binary =
        crate::run_guidance::amplihack_binary().map_err(|_| limit_resume::NOTE_NOT_STARTED)?;
    let child = start(&binary, root, login, stop)?;
    reap(child);
    Ok(())
}

/// Starts the command with `binary` and returns the running child.
fn start(binary: &Path, root: &Path, login: &str, stop: &str) -> Result<Child, &'static str> {
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    let input = stop_file(stop).map_err(|_| limit_resume::NOTE_NOT_STARTED)?;
    Command::new(binary)
        .args(NOTE_LIMIT_ARGS)
        .arg(login)
        .env(amplihack_utils::rotator_status::ROOT_ENV, root)
        .stdin(Stdio::from(input))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .map_err(|_| limit_resume::NOTE_NOT_STARTED)
}

/// An unlinked, owner-only file holding `stop`, positioned at its start.
/// Writing it never waits on the child, unlike a pipe that could fill.
fn stop_file(stop: &str) -> std::io::Result<std::fs::File> {
    let mut file = tempfile::tempfile()?;
    file.write_all(stop.as_bytes())?;
    file.rewind()?;
    Ok(file)
}

/// Reaps `child` on its own thread when it exits, so it does not stay a
/// zombie while the hook waits for a swap. Nothing waits for that thread.
/// A thread that cannot be created is no reaper: the command still runs,
/// and an exited one stays a zombie only until the hook exits.
fn reap(mut child: Child) {
    let _ = std::thread::Builder::new().spawn(move || {
        let _ = child.wait();
    });
}

#[cfg(test)]
mod tests {
    //! The real start, against a stand-in `amplihack` script, with no
    //! clock. The script first reads a FIFO the test holds, so it blocks
    //! until the test releases it. [`start`] returning while the script is
    //! blocked shows that the hook does not wait for the command. The test
    //! then releases the FIFO, and the script writes its argv, its root
    //! variable and its standard input under the root, and last opens a
    //! second FIFO, which tells the test it has finished. The CLI side of
    //! the same contract is run against the real binary in
    //! `crates/amplihack-cli/tests/issue_3392_shared_login.rs`.
    use super::*;
    use std::ffi::CString;
    use std::fs;
    use std::io::Read;
    use std::os::unix::ffi::OsStrExt;
    use std::path::PathBuf;

    fn mkfifo(path: &Path) {
        let c = CString::new(path.as_os_str().as_bytes()).unwrap();
        // SAFETY: `c` is a valid NUL-terminated path for the call's length.
        let rc = unsafe { libc::mkfifo(c.as_ptr(), 0o600) };
        assert_eq!(rc, 0, "mkfifo {}", path.display());
    }

    /// The stand-in, a root holding the two FIFOs, and the root's path.
    fn stand_in() -> (tempfile::TempDir, PathBuf, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("amplihack");
        let root_var = amplihack_utils::rotator_status::ROOT_ENV;
        let script = format!(
            "#!/bin/sh\n\
             r=\"${root_var}\"\n\
             cat \"$r/gate\" > /dev/null\n\
             printf '%s\\n' \"$@\" > \"$r/argv\"\n\
             printf '%s' \"$r\" > \"$r/root\"\n\
             cat > \"$r/stdin\"\n\
             : > \"$r/done\"\n"
        );
        // No write descriptor in this process, so no ETXTBSY (#3699).
        crate::test_support::write_executable_with_mode(&bin, &script, 0o700);
        let root = tempfile::tempdir().unwrap();
        mkfifo(&root.path().join("gate"));
        mkfifo(&root.path().join("done"));
        (dir, bin, root)
    }

    #[test]
    fn the_hand_off_returns_before_the_command_runs_and_passes_the_contract() {
        let (_dir, bin, root) = stand_in();
        let r = root.path();
        let mut child = start(&bin, r, "work", "the stop text").expect("started");
        // The stand-in is still blocked on the gate: it has written nothing.
        assert!(!r.join("argv").exists(), "the hook waited for the command");
        assert!(
            child.try_wait().unwrap().is_none(),
            "the command ended early"
        );
        release_and_wait(r);
        assert!(child.wait().unwrap().success());
        let argv = fs::read_to_string(r.join("argv")).unwrap();
        assert_eq!(argv, "profile\nnote-limit\n--\nwork\n");
        let seen_root = fs::read_to_string(r.join("root")).unwrap();
        assert_eq!(Path::new(&seen_root), r);
        let stdin = fs::read_to_string(r.join("stdin")).unwrap();
        assert_eq!(stdin, "the stop text");
    }

    /// Releases the stand-in's gate (opens it for writing and closes it)
    /// and returns once the stand-in opens `done`, its last act.
    fn release_and_wait(r: &Path) {
        drop(
            fs::OpenOptions::new()
                .write(true)
                .open(r.join("gate"))
                .unwrap(),
        );
        let mut done = String::new();
        fs::File::open(r.join("done"))
            .unwrap()
            .read_to_string(&mut done)
            .unwrap();
    }

    #[test]
    fn note_finds_the_binary_starts_it_and_returns_before_it_runs() {
        let _lock = crate::test_support::env_lock()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let (_dir, bin, root) = stand_in();
        let r = root.path();
        let _bin = crate::test_support::EnvVarGuard::set(
            crate::run_guidance::BINARY_OVERRIDE_ENV,
            bin.to_str().unwrap(),
        );
        assert_eq!(note(r, "work", "the stop text"), Ok(()));
        assert!(!r.join("argv").exists(), "the hook waited for the command");
        release_and_wait(r);
        let argv = fs::read_to_string(r.join("argv")).unwrap();
        assert_eq!(argv, "profile\nnote-limit\n--\nwork\n");
        let stdin = fs::read_to_string(r.join("stdin")).unwrap();
        assert_eq!(stdin, "the stop text");
    }

    #[test]
    fn a_binary_that_cannot_start_is_not_started() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("no-such-amplihack");
        assert_eq!(
            start(&missing, dir.path(), "work", "x").err(),
            Some(limit_resume::NOTE_NOT_STARTED)
        );
    }
}
