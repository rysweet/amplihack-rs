//! A Codex login refusal from an account whose limit is spent (issue #3599).
//!
//! The Codex adapter of the recipe runner prints one fixed category for every
//! login refusal, and an account at 100% of a usage window meets the same
//! category. The classifier alone cannot tell them apart, so a verdict of
//! `authentication` on that category is checked against the account's own
//! rate-limit reading (`amplihack_utils::codex_capacity`, issue #2001), which
//! makes no model call. A window at or above 100% makes the verdict
//! `usage_limit`. An account with room keeps `authentication`. A reading that
//! fails keeps `authentication`, and the reading's error is added to the
//! verdict's evidence, so the failure stays visible and is never reclassed
//! on a guess.
//!
//! The account read is the step's `CODEX_HOME` when set, otherwise
//! `$HOME/.codex`, the same account the harness ran under. Nothing here
//! retries or waits: one reading, bounded by the reader's own deadline.

use super::failure_class::{FailureClass, FailureVerdict};
use super::failure_markers::AUTHENTICATION_MARKERS;
use amplihack_utils::codex_capacity::{self, Outcome, Reading};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The signal of a verdict reclassed here: fixed text, never the reading's.
pub(crate) const ACCOUNT_LIMIT_SIGNAL: &str = "codex account limit reached";

/// Reclasses `verdict` as `usage_limit` when it is the Codex login refusal and
/// the account's own reading shows a window at its limit.
pub(super) fn reclass(verdict: &mut FailureVerdict) {
    if !applies(verdict) {
        return;
    }
    let Some(home) = codex_home() else {
        note(verdict, "no Codex account folder could be found");
        return;
    };
    let (secs, _) = codex_capacity::timeout_from_env();
    reclass_with(
        verdict,
        &codex_capacity::codex_bin(),
        &home,
        Duration::from_secs(secs),
    );
}

/// [`reclass`] with the reader's program, account folder and deadline given.
pub(super) fn reclass_with(
    verdict: &mut FailureVerdict,
    bin: &OsStr,
    home: &Path,
    timeout: Duration,
) {
    if !applies(verdict) {
        return;
    }
    match codex_capacity::read_account(bin, home, timeout) {
        Outcome::Ok(reading) if limit_reached(&reading) => {
            verdict.class = FailureClass::UsageLimit;
            verdict.signal = Some(ACCOUNT_LIMIT_SIGNAL);
        }
        Outcome::Ok(_) => {}
        Outcome::NotSignedIn => note(verdict, "the account is not signed in"),
        Outcome::Timeout => note(verdict, "the reading timed out"),
        Outcome::Error(why) => note(verdict, &why),
        _ => note(
            verdict,
            "the reading gave an answer this version does not know",
        ),
    }
}

/// Whether `verdict` is the Codex adapter's login refusal.
fn applies(verdict: &FailureVerdict) -> bool {
    verdict.class == FailureClass::Authentication
        && verdict
            .signal
            .is_some_and(|s| AUTHENTICATION_MARKERS.contains(&s))
}

/// Whether any window of `reading` is at or above 100% used.
pub(crate) fn limit_reached(reading: &Reading) -> bool {
    reading
        .windows
        .iter()
        .any(|w| w.used_percent.is_some_and(|p| p >= 100.0))
}

fn codex_home() -> Option<PathBuf> {
    std::env::var_os("CODEX_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|v| !v.is_empty())
                .map(|h| PathBuf::from(h).join(".codex"))
        })
}

fn note(verdict: &mut FailureVerdict, why: &str) {
    let line = format!(
        "[issue 3599] the Codex account's rate-limit reading failed, so the login refusal keeps \
         its class: {}",
        why.chars().take(200).collect::<String>()
    );
    verdict.evidence = if verdict.evidence.is_empty() {
        line
    } else {
        format!("{}\n{line}", verdict.evidence)
    };
}

#[cfg(test)]
#[path = "tests_auth_limit.rs"]
mod tests;
