//! The wait's two lines in the run's recipe log (issue #2731).
//!
//! The wait's `progress` lines go to the step's agent-stderr file, which the
//! recipe runner keeps but does not stream. A reader watching the recipe log
//! saw only the runner's `working (Ns elapsed)` heartbeat, so a step that
//! slept for hours looked hung and runs were stopped on that reading. A
//! detached run now exports its log's absolute path in
//! `AMPLIHACK_RECIPE_LOG`, and each wait appends its `start` and `end` lines
//! there as well.
//!
//! The log is a report and never evidence. Anything the runner's child
//! writes to its own output reaches the same file, so a line in a wait's
//! shape proves nothing about a wait: nothing in the control path reads this
//! file back. Which waits a step may still make comes from `marks`, which
//! login it is on from the rotator's own files through `fingerprint`, and
//! which login a retry runs on from `RetryMove`. Both writers append whole
//! lines (`recipe::detach::copy_output` holds an unterminated tail), so a
//! wait's line always stands on a line of its own.
//!
//! The write is best effort and silent. The stderr lines already carry the
//! information, so a log that cannot be appended to never changes what the
//! step does. Nothing is ever written to `AMPLIHACK_RECIPE_LOG_JSONL`:
//! appending plain text to the runner's own JSONL schema would corrupt it.
//!
//! Tested in `tests_recipe_log.rs`.

use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};

/// The marker a detached run sets for its children. Internal: never read
/// from a `config.toml`, a recipe spec or a step's declared environment.
pub(crate) const RECIPE_LOG_ENV: &str = "AMPLIHACK_RECIPE_LOG";
/// Private per-attempt file whose lines the foreground runner prints to stderr.
pub(crate) const RECIPE_LOG_RELAY_ENV: &str = "AMPLIHACK_RECIPE_LOG_RELAY";

/// The log to append to, from the marker's raw value. A relative path is
/// refused rather than resolved, because the step's working directory is
/// repository content.
pub(super) fn path_from(raw: Option<OsString>) -> Option<PathBuf> {
    let path = PathBuf::from(raw?);
    (!path.as_os_str().is_empty() && path.is_absolute()).then_some(path)
}

/// Appends `line` to the recipe log named in the environment, if any. Every
/// failure is silent.
pub(super) fn append(line: &str) {
    let _ = append_checked(RECIPE_LOG_ENV, line);
}

/// Append to a log named by an internal recipe marker. An unset marker
/// needs no write. A configured path or write that is refused is reported.
pub(crate) fn append_checked(marker: &str, line: &str) -> std::io::Result<()> {
    let Some(raw) = std::env::var_os(marker) else {
        return Ok(());
    };
    let path = path_from(Some(raw)).ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("{marker} must name an absolute path"),
        )
    })?;
    append_to(&path, line)
}

/// One line, `<line>\n`, in a single write on an append descriptor. The file
/// is created `0600` and must be a regular file this user owns, with one
/// link and no group or other mode bits; the final component is never
/// followed as a symlink (`O_NOFOLLOW` guards that component only, not the
/// parent directories, which the detached run owns) and no parent directory
/// is ever created.
pub(super) fn append_to(path: &Path, line: &str) -> std::io::Result<()> {
    let mut file = amplihack_utils::secure_files::open_private_nofollow(path)?;
    file.write_all(format!("{line}\n").as_bytes())
}
