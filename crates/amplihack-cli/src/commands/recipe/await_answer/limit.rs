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

/// Looks for the limit's words in a standard error of any length, given as it
/// arrives. It keeps only what a phrase split between two reads needs.
#[derive(Default)]
pub(crate) struct LimitWords {
    tail: Vec<u8>,
    said: bool,
}

impl LimitWords {
    /// Reads the next part of the standard error.
    pub(crate) fn read(&mut self, part: &[u8]) {
        self.tail.extend(part.iter().map(u8::to_ascii_lowercase));
        self.said |= LIMIT_PHRASES
            .iter()
            .any(|p| self.tail.windows(p.len()).any(|w| w == p.as_bytes()));
        let longest = LIMIT_PHRASES.iter().map(|p| p.len()).max().unwrap_or(0);
        let spent = self.tail.len().saturating_sub(longest.saturating_sub(1));
        self.tail.drain(..spent);
    }

    /// Whether a `gh` that ended with `status` and wrote what was read met the
    /// limit.
    pub(crate) fn is_limit(&self, status: ExitStatus) -> bool {
        !status.success() && (status.code() == Some(SPENT_EXIT) || self.said)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::process::ExitStatusExt;

    use super::*;

    #[test]
    fn a_phrase_split_between_reads_is_found() {
        let failed = ExitStatus::from_raw(1 << 8);
        for phrase in LIMIT_PHRASES {
            for cut in 1..phrase.len() {
                let mut words = LimitWords::default();
                words.read(&phrase.as_bytes()[..cut]);
                words.read(phrase[cut..].to_ascii_uppercase().as_bytes());
                assert!(words.is_limit(failed), "{phrase} at {cut}");
                assert!(!words.is_limit(ExitStatus::from_raw(0)), "{phrase}");
            }
        }
    }
}
