//! Issue #3392: the one program the `limit-resume` hook starts besides
//! `tmux`. A limit stop on the rotator's live login, in a session on
//! `~/.claude`, is handed to `amplihack profile note-limit`, which records
//! it with the writer recipe and agent steps use, so the rotator moves at
//! once instead of at its next reading. It lives outside `limit_resume/`,
//! whose sources start only `tmux` (see `limit_resume_source_scan.rs`).
//! The argv is fixed, no shell runs, and the stop text goes on standard
//! input only; the command's output is dropped.

use crate::limit_resume;
use std::io::Write;
use std::path::Path;

/// Issue #3392: runs `amplihack profile note-limit <login>` under `root`
/// with `stop` on its standard input, and waits for it. Its output is
/// dropped, so nothing reaches the session; `Err` is a fixed word.
pub(crate) fn note(root: &Path, login: &str, stop: &str) -> Result<(), &'static str> {
    use std::process::{Command, Stdio};
    let binary =
        crate::run_guidance::amplihack_binary().map_err(|_| limit_resume::NOTE_NOT_STARTED)?;
    let mut child = Command::new(binary)
        .args(["profile", "note-limit", "--", login])
        .env(amplihack_utils::rotator_status::ROOT_ENV, root)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| limit_resume::NOTE_NOT_STARTED)?;
    // A write that fails leaves the command with no text, which records
    // nothing; its exit status still says whether it ran.
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(stop.as_bytes());
    }
    match child.wait() {
        Ok(status) if status.success() => Ok(()),
        _ => Err(limit_resume::NOTE_FAILED),
    }
}
