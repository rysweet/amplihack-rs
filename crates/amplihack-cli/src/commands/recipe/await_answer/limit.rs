//! Telling a spent GitHub allowance apart from every other `gh` failure.

use std::process::ExitStatus;

/// The status a `gh` wrapper exits with when the allowance is spent.
const SPENT_EXIT: i32 = 75;
/// What `gh` writes when GitHub declines a request for a rate limit, primary
/// or secondary, in lower case. A bare 403 is not one: it is also how a
/// missing permission reads.
const LIMIT_PHRASES: &[&str] = &[
    "rate limit exceeded",
    "rate limit already exceeded",
    "secondary rate limit",
    "abuse detection",
    "http 429",
];

/// A `gh` command that failed because the allowance is spent. `recipe await`
/// takes it as "not yet" in the check it makes before it pauses.
#[derive(Debug, thiserror::Error)]
#[error("gh {command} failed ({status})")]
pub(crate) struct GitHubLimit {
    pub command: String,
    pub status: ExitStatus,
}

/// Whether a `gh` that ended with `status` and wrote `stderr` met the limit.
pub(crate) fn is_limit(status: ExitStatus, stderr: &[u8]) -> bool {
    if status.success() {
        return false;
    }
    let text = String::from_utf8_lossy(stderr).to_ascii_lowercase();
    status.code() == Some(SPENT_EXIT) || LIMIT_PHRASES.iter().any(|p| text.contains(p))
}
