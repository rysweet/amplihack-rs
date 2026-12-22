//! The event that shows a harness's model service answers (issue #3599).
//!
//! A goal-loop run whose turns fail twice before the agent starts because
//! the model service cannot be reached waits for this event, not for its
//! owner. The event is a tool call by an agent step of any recipe run in the
//! same work root, on the same harness: the step's PostToolUse hook runs
//! `amplihack recipe guidance deliver`, and a tool call means the model
//! service has answered at least once.
//!
//! The waiting side, [`arm_answer_wait`], arms a wake FIFO ([`Waiter`]) in
//! `<work root>/events/harness/<harness>/`; the hook side, [`record_answer`],
//! writes one byte to every FIFO armed there ([`notify`]). A byte arrives
//! only from a tool call made after the waiter armed, so it is always newer
//! than the start of the wait. Nothing here sleeps, polls or sets a timer:
//! the waiter blocks in `poll(2)` with no timeout. A stop signal ends it,
//! and `recipe guidance wait -- <this command>` stops it when guidance
//! arrives first.

use super::GuideError;
use super::fs_safety::{check_dir, ensure_private_chain};
use super::wake::{Waiter, notify};
use super::watch::wait_readable;
use std::path::{Path, PathBuf};

/// The harnesses whose steps record the event.
pub(crate) const HARNESSES: &[&str] = &["claude", "codex", "copilot", "gemini", "agy"];

/// The folder below the work root that holds one folder per harness.
const EVENTS_DIR: &str = "events";
/// The folder below [`EVENTS_DIR`] for harness events.
const HARNESS_DIR: &str = "harness";

/// The hook event that shows the model answered: a tool call finished.
pub(crate) const ANSWER_EVENT: &str = "PostToolUse";

/// The variable the hooks binary sets on `recipe guidance deliver` to say
/// which hook event runs it.
pub(crate) const HOOK_EVENT_ENV: &str = "AMPLIHACK_HOOK_EVENT";

/// `<work root>/events/harness/<harness>`, or `None` for a harness outside
/// [`HARNESSES`].
pub(crate) fn harness_dir(work_root: &Path, harness: &str) -> Option<PathBuf> {
    HARNESSES
        .contains(&harness)
        .then(|| work_root.join(EVENTS_DIR).join(HARNESS_DIR).join(harness))
}

/// Wakes every run that waits for `harness`'s model service in
/// `work_root`. Creates nothing. Returns one warning line when a waiter may
/// not have been woken; `None` when every armed waiter was woken or none
/// was armed.
pub(crate) fn record_answer(work_root: &Path, harness: &str) -> Option<String> {
    let dir = harness_dir(work_root, harness)?;
    notify(&dir)
}

/// Arms the wait for a tool call by a step on `harness` in `work_root`. The
/// work root must exist; the folders below it are made (0700) when missing.
/// A tool call recorded after this returns ends [`AnswerWait::wait`].
///
/// # Errors
///
/// [`GuideError::Usage`] for a harness outside [`HARNESSES`],
/// [`GuideError::NotFound`] when the work root is missing,
/// [`GuideError::Unsafe`] when a folder fails the trust rule, and
/// [`GuideError::Io`] when the wake cannot be armed.
pub(crate) fn arm_answer_wait(work_root: &Path, harness: &str) -> Result<AnswerWait, GuideError> {
    let dir = harness_dir(work_root, harness).ok_or_else(|| {
        GuideError::Usage(format!(
            "the harness must be one of {}",
            HARNESSES.join(", ")
        ))
    })?;
    if !check_dir(work_root)? {
        return Err(GuideError::NotFound(format!(
            "the work root {} does not exist",
            work_root.display()
        )));
    }
    ensure_private_chain(work_root, &[EVENTS_DIR, HARNESS_DIR, harness])?;
    let waiter = Waiter::arm(&dir)?;
    Ok(AnswerWait { dir, waiter })
}

/// An armed wait for a harness event.
#[derive(Debug)]
pub(crate) struct AnswerWait {
    dir: PathBuf,
    waiter: Waiter,
}

impl AnswerWait {
    /// Blocks, with no timeout, until a wake byte arrives.
    ///
    /// # Errors
    ///
    /// [`GuideError::Io`] when `poll` fails.
    pub(crate) fn wait(mut self) -> Result<(), GuideError> {
        loop {
            let ready = wait_readable(&[self.waiter.as_raw_fd()]).map_err(|e| {
                GuideError::Io(format!("cannot wait on {}: {e}", self.dir.display()))
            })?;
            if ready[0] && self.waiter.take() > 0 {
                return Ok(());
            }
        }
    }
}

#[cfg(test)]
#[path = "harness_event_tests.rs"]
mod tests;
