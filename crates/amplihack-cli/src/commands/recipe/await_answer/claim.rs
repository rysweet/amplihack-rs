//! Issue #3931: the single claim a `recipe resume` takes on its run: an
//! exclusive, non-blocking `flock` on `resume.lock` in the run folder, held
//! until the process exits (see [`super::resume`]).

use std::path::Path;
use std::sync::OnceLock;

use anyhow::{Context, Result, bail};

use super::record::current_euid;

/// The claimed `resume.lock`, held open (and so locked) until the process
/// exits.
static CLAIM: OnceLock<std::fs::File> = OnceLock::new();
/// The lock file a resume claims in the run folder.
pub(crate) const RESUME_LOCK_FILE: &str = "resume.lock";

/// Why a resume could not claim its run.
#[derive(Debug)]
pub(crate) enum ClaimError {
    /// Another process holds the claim.
    Held,
    Io(std::io::Error),
}

/// Takes `resume.lock` in `run_dir` without blocking: a regular file of
/// this user, opened without following a link, created private.
pub(crate) fn try_claim(run_dir: &Path) -> std::result::Result<std::fs::File, ClaimError> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let path = run_dir.join(RESUME_LOCK_FILE);
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&path)
        .map_err(ClaimError::Io)?;
    let meta = file.metadata().map_err(ClaimError::Io)?;
    if !meta.file_type().is_file() || meta.uid() != current_euid() {
        return Err(ClaimError::Io(std::io::Error::other(
            "not a regular file of this user",
        )));
    }
    match fs4::fs_std::FileExt::try_lock_exclusive(&file) {
        Ok(true) => Ok(file),
        Ok(false) => Err(ClaimError::Held),
        Err(error) => Err(ClaimError::Io(error)),
    }
}

/// Claims the run for this process until it exits (see the module docs).
pub(super) fn claim_run(run_dir: &Path, run_id: &str) -> Result<()> {
    // One run per process: `resume` may already hold it on the way to
    // `resume_dead`.
    if CLAIM.get().is_some() {
        return Ok(());
    }
    match try_claim(run_dir) {
        Ok(file) => {
            if CLAIM.set(file).is_err() {
                bail!("a run is already claimed in this process");
            }
            Ok(())
        }
        Err(ClaimError::Held) => {
            bail!("run {run_id} is already being resumed by another process; nothing was started")
        }
        Err(ClaimError::Io(error)) => Err(error).with_context(|| {
            format!(
                "cannot claim {} to resume run {run_id}",
                run_dir.join(RESUME_LOCK_FILE).display()
            )
        }),
    }
}
