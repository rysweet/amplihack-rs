//! A launch that was turned away: its exit status and its one reason line.
//!
//! The status means that the turn did no work that a second attempt would
//! repeat. The line is built only from fixed words and one parsed instant: no
//! account, profile, path or program name, and no text of the client. See
//! docs/reference/usage-limit-waits.md.

use crate::command_error;
use crate::commands::recipe::run::limit_patterns::LimitKind;

/// `amplihack <program>` was turned away.
pub const TURNED_AWAY_EXIT: i32 = 83;

const PREFIX: &str = "amplihack.launch.turned_away";

/// Why a launch was turned away.
#[cfg_attr(not(unix), allow(dead_code))]
pub(crate) enum Reason {
    /// A usage limit with the wait switched off. `reset` is the epoch the
    /// limit message stated, if it stated one.
    UsageLimit {
        kind: LimitKind,
        reset: Option<i64>,
    },
    /// A rate limit (429) with the wait switched off.
    RateLimit,
    SignInRejected,
    ProgramUnavailable,
}

/// The reason line for `reason`.
pub(crate) fn line(reason: &Reason) -> String {
    let word = match reason {
        Reason::UsageLimit { .. } => "usage_limit",
        Reason::RateLimit => "rate_limit",
        Reason::SignInRejected => "sign_in_rejected",
        Reason::ProgramUnavailable => "program_unavailable",
    };
    let mut line = format!("{PREFIX} reason={word}");
    if let Reason::UsageLimit { kind, reset } = reason {
        line.push_str(&format!(" kind={}", kind.token()));
        if let Some(at) = reset.and_then(|t| chrono::DateTime::from_timestamp(t, 0)) {
            line.push_str(&format!(" reset={}", at.format("%Y-%m-%dT%H:%M:%SZ")));
        }
    }
    line
}

/// Set on a launch the supervisor itself starts for a step it has moved to
/// another harness: that launch writes no reason line, so no caller moves the
/// step a second time. The value is the supervisor's pid, so a launch nested
/// further down, which only inherits it, still reports.
#[cfg(unix)]
const SILENT_ENV: &str = "AMPLIHACK_TURNED_AWAY_SILENT";

/// Makes the launch `cmd` starts write no reason line.
#[cfg(unix)]
pub(crate) fn silence(cmd: &mut std::process::Command) {
    cmd.env(SILENT_ENV, std::process::id().to_string());
}

#[cfg(unix)]
fn silenced() -> bool {
    let parent = std::os::unix::process::parent_id().to_string();
    std::env::var_os(SILENT_ENV).is_some_and(|by| by == parent.as_str())
}

#[cfg(not(unix))]
fn silenced() -> bool {
    false
}

/// Writes the reason line to stderr.
pub(crate) fn report(reason: &Reason) {
    if !silenced() {
        eprintln!("{}", line(reason));
    }
}

/// Writes `error` as `main` would, then the reason line, and returns the
/// error that ends the process with [`TURNED_AWAY_EXIT`], which keeps
/// `error`'s words for a caller in this process.
pub(crate) fn launch_error(reason: Reason, error: anyhow::Error) -> anyhow::Error {
    let words = format!("{error:#}");
    eprintln!("error: {words}");
    report(&reason);
    command_error::never_started_error(TURNED_AWAY_EXIT).context(words)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_reason_has_one_fixed_line() {
        let usage = |kind, reset| line(&Reason::UsageLimit { kind, reset });
        // 2026-10-18 15:30:00 UTC.
        assert_eq!(
            usage(LimitKind::Session, Some(1_792_337_400)),
            "amplihack.launch.turned_away reason=usage_limit kind=session \
             reset=2026-10-18T15:30:00Z"
        );
        for (kind, word) in [
            (LimitKind::Session, "session"),
            (LimitKind::Weekly, "weekly"),
            (LimitKind::Spend, "spend"),
            (LimitKind::Credits, "credits"),
        ] {
            assert_eq!(
                usage(kind, None),
                format!("amplihack.launch.turned_away reason=usage_limit kind={word}")
            );
        }
        for (reason, word) in [
            (Reason::RateLimit, "rate_limit"),
            (Reason::SignInRejected, "sign_in_rejected"),
            (Reason::ProgramUnavailable, "program_unavailable"),
        ] {
            assert_eq!(
                line(&reason),
                format!("amplihack.launch.turned_away reason={word}")
            );
        }
    }
}
