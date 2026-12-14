//! Issue #3392: the one program the `limit-resume` hook starts besides
//! `tmux`. A limit stop on the rotator's live login, in a session on
//! `~/.claude`, is handed to `amplihack profile note-limit`, which records
//! it with the writer recipe and agent steps use, so the rotator moves at
//! once instead of at its next reading. It lives outside `limit_resume/`,
//! whose sources start only `tmux` (see `limit_resume_source_scan.rs`).
//! The argv is fixed ([`NOTE_LIMIT_ARGS`], shared with the CLI), no shell
//! runs, and the stop text goes on standard input only; the command's
//! output is dropped. Its exit status says whether anything was recorded,
//! and every status but `0` becomes a fixed `detail` the hook logs.

use crate::limit_resume;
use amplihack_utils::rotator_status::note_limit::{
    NOTE_LIMIT_ARGS, NOTE_LIMIT_NO_LEDGER, NOTE_LIMIT_UNRECOGNISED,
};
use std::io::Write;
use std::path::Path;

/// Issue #3392: runs `amplihack profile note-limit -- <login>` under `root`
/// with `stop` on its standard input, and waits for it. Its output is
/// dropped, so nothing reaches the session; `Err` is a fixed word, one of
/// [`limit_resume::LIMIT_NOTE_FAILURES`].
pub(crate) fn note(root: &Path, login: &str, stop: &str) -> Result<(), &'static str> {
    let binary =
        crate::run_guidance::amplihack_binary().map_err(|_| limit_resume::NOTE_NOT_STARTED)?;
    note_with(&binary, root, login, stop)
}

/// [`note`] with the `amplihack` binary given.
fn note_with(binary: &Path, root: &Path, login: &str, stop: &str) -> Result<(), &'static str> {
    use std::process::{Command, Stdio};
    let mut child = Command::new(binary)
        .args(NOTE_LIMIT_ARGS)
        .arg(login)
        .env(amplihack_utils::rotator_status::ROOT_ENV, root)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| limit_resume::NOTE_NOT_STARTED)?;
    // A write that fails leaves the command with no text, which it reports
    // as unrecognised; its exit status still says what happened.
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(stop.as_bytes());
    }
    match child.wait().map(|status| status.code()) {
        Ok(Some(0)) => Ok(()),
        Ok(Some(NOTE_LIMIT_UNRECOGNISED)) => Err(limit_resume::NOTE_UNRECOGNISED),
        Ok(Some(NOTE_LIMIT_NO_LEDGER)) => Err(limit_resume::NOTE_NO_LEDGER),
        _ => Err(limit_resume::NOTE_FAILED),
    }
}

#[cfg(test)]
mod tests {
    //! The real spawn, against a stand-in `amplihack` script. The script
    //! writes its argv and standard input under the profile root it is
    //! given in the root variable, which proves the variable arrives, and
    //! exits with the status in `<root>/code`. It is written once, so no
    //! test executes a file another test is still writing. The CLI side of
    //! the same contract is run against the real binary in
    //! `crates/amplihack-cli/tests/issue_3392_shared_login.rs`.
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use std::sync::OnceLock;

    fn stand_in() -> &'static Path {
        static BIN: OnceLock<(tempfile::TempDir, PathBuf)> = OnceLock::new();
        let (_, bin) = BIN.get_or_init(|| {
            let dir = tempfile::tempdir().unwrap();
            let bin = dir.path().join("amplihack");
            let root = format!("${}", amplihack_utils::rotator_status::ROOT_ENV);
            let script = format!(
                "#!/bin/sh\n\
                 printf '%s\\n' \"$@\" > \"{root}/argv\"\n\
                 cat > \"{root}/stdin\"\n\
                 exit \"$(cat \"{root}/code\")\"\n"
            );
            fs::write(&bin, script).unwrap();
            fs::set_permissions(&bin, fs::Permissions::from_mode(0o700)).unwrap();
            (dir, bin)
        });
        bin
    }

    /// A profile root whose stand-in run exits `code`.
    fn root_exiting(code: i32) -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("code"), code.to_string()).unwrap();
        root
    }

    #[test]
    fn the_hand_off_runs_the_shared_argv_with_the_root_and_the_stop_on_stdin() {
        let root = root_exiting(0);
        let r = root.path();
        assert_eq!(note_with(stand_in(), r, "work", "the stop text"), Ok(()));
        let argv = fs::read_to_string(r.join("argv")).unwrap();
        assert_eq!(argv, "profile\nnote-limit\n--\nwork\n");
        let stdin = fs::read_to_string(r.join("stdin")).unwrap();
        assert_eq!(stdin, "the stop text");
    }

    #[test]
    fn each_exit_status_is_its_own_detail() {
        for (code, want) in [
            (NOTE_LIMIT_UNRECOGNISED, limit_resume::NOTE_UNRECOGNISED),
            (NOTE_LIMIT_NO_LEDGER, limit_resume::NOTE_NO_LEDGER),
            (1, limit_resume::NOTE_FAILED),
            (2, limit_resume::NOTE_FAILED),
        ] {
            let root = root_exiting(code);
            let got = note_with(stand_in(), root.path(), "work", "x");
            assert_eq!(got, Err(want), "exit {code}");
        }
    }

    #[test]
    fn a_binary_that_cannot_start_is_not_started() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("no-such-amplihack");
        assert_eq!(
            note_with(&missing, dir.path(), "work", "x"),
            Err(limit_resume::NOTE_NOT_STARTED)
        );
    }
}
