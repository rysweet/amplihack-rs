//! Issue #3819: a Gemini run takes the recipe runner's rate-limit retry over.
//!
//! recipe-runner-rs retries a failed agent step on any program but Codex whose
//! output contains `rate limit`, `too many requests`, or `429` or `reset in`
//! with their context (a status word before the `429`, as in `"code": 429`),
//! waiting 60s, then 120s, and so on up to 600s, five times by default. A Codex
//! step is judged by the error that closes its run. Gemini CLI 0.74.0 reports
//! every quota stop with `"code": 429` (see
//! `launch/fixtures/gemini-json-output-0.74.0.ts.txt`), so the runner would
//! relaunch a quota that lifts in hours five more times over about 25
//! minutes before amplihack's limit line reached the run's verdict, and the
//! goal loop's limit wait.
//!
//! So a run whose agent binary is `gemini` sets
//! `AMPLIHACK_RATELIMIT_MAX_RETRIES=0` for the runner, unless the operator
//! set it, and [`OWNER_ENV`] beside it. `amplihack gemini`, which reads the
//! report, sees that pair and starts Gemini again itself after the stops
//! that are short-lived (`launch::gemini_relaunch`).
//!
//! The pair also says whose the zero is. A nested `amplihack recipe run`
//! inherits it, and one on another binary clears it, so that its runner
//! keeps the retry it has by default.
//!
//! The choice follows the program of the run, not the one a step names with
//! `agent_binary`.

use std::ffi::OsStr;

/// The runner's variable for its rate-limit retry count.
pub(crate) const RUNNER_RETRIES_ENV: &str = "AMPLIHACK_RATELIMIT_MAX_RETRIES";

/// Set to `1` beside [`RUNNER_RETRIES_ENV`] when amplihack, not the operator,
/// set that to `0`.
pub(crate) const OWNER_ENV: &str = "AMPLIHACK_RATELIMIT_RETRIES_TAKEN_OVER";

/// The count amplihack sets.
const OFF: &str = "0";

/// What a run does with the two inherited variables.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RunnerRetries {
    /// Set the pair: the runner does not retry and `amplihack gemini` does.
    TakeOver,
    /// Remove both: the zero was an outer Gemini run's, not the operator's.
    Clear,
    /// Leave the count as it is, unset or the operator's.
    Leave,
}

/// Whether `count` and `owner`, the values of the two variables, are the
/// pair amplihack sets. A count changed since is the operator's.
fn set_by_amplihack(count: Option<&OsStr>, owner: Option<&OsStr>) -> bool {
    owner.is_some_and(|o| o == "1") && count.is_some_and(|c| c == OFF)
}

/// What a run of `agent_binary` does, given the inherited values.
fn runner_retries(
    agent_binary: &str,
    count: Option<&OsStr>,
    owner: Option<&OsStr>,
) -> RunnerRetries {
    let ours = set_by_amplihack(count, owner);
    match (agent_binary == "gemini", ours) {
        (true, true) => RunnerRetries::TakeOver,
        (true, false) if count.is_none() => RunnerRetries::TakeOver,
        (false, true) => RunnerRetries::Clear,
        _ => RunnerRetries::Leave,
    }
}

/// `env` with the two variables as a run of `agent_binary` needs them.
pub(crate) fn apply(
    env: crate::env_builder::EnvBuilder,
    agent_binary: &str,
) -> crate::env_builder::EnvBuilder {
    let (count, owner) = (
        std::env::var_os(RUNNER_RETRIES_ENV),
        std::env::var_os(OWNER_ENV),
    );
    match runner_retries(agent_binary, count.as_deref(), owner.as_deref()) {
        RunnerRetries::TakeOver => env.set(RUNNER_RETRIES_ENV, OFF).set(OWNER_ENV, "1"),
        RunnerRetries::Clear => env.unset(RUNNER_RETRIES_ENV).unset(OWNER_ENV),
        // A stale owner mark must not claim an operator's later zero.
        RunnerRetries::Leave => env.unset(OWNER_ENV),
    }
}

/// Whether this process runs in a Gemini run whose rate-limit retry
/// amplihack took over.
pub(crate) fn retries_are_amplihacks() -> bool {
    set_by_amplihack(
        std::env::var_os(RUNNER_RETRIES_ENV).as_deref(),
        std::env::var_os(OWNER_ENV).as_deref(),
    )
}

#[cfg(test)]
mod tests {
    use super::{RunnerRetries, runner_retries};
    use std::ffi::OsStr;

    const OTHERS: [&str; 4] = ["claude", "codex", "copilot", "amplifier"];

    fn decide(binary: &str, count: Option<&str>, owner: Option<&str>) -> RunnerRetries {
        runner_retries(binary, count.map(OsStr::new), owner.map(OsStr::new))
    }

    #[test]
    fn a_gemini_run_takes_the_runners_rate_limit_retry_over() {
        assert_eq!(decide("gemini", None, None), RunnerRetries::TakeOver);
        // Nested in another Gemini run.
        assert_eq!(
            decide("gemini", Some("0"), Some("1")),
            RunnerRetries::TakeOver
        );
    }

    #[test]
    fn an_operators_own_setting_is_kept() {
        for count in ["0", "2", ""] {
            assert_eq!(decide("gemini", Some(count), None), RunnerRetries::Leave);
            for binary in OTHERS {
                assert_eq!(decide(binary, Some(count), None), RunnerRetries::Leave);
            }
        }
        // Set inside a Gemini run, over amplihack's zero.
        for binary in ["gemini", "claude"] {
            assert_eq!(decide(binary, Some("3"), Some("1")), RunnerRetries::Leave);
        }
    }

    #[test]
    fn another_binary_nested_in_a_gemini_run_gets_the_runners_retry_back() {
        for binary in OTHERS {
            assert_eq!(decide(binary, None, None), RunnerRetries::Leave, "{binary}");
            assert_eq!(
                decide(binary, Some("0"), Some("1")),
                RunnerRetries::Clear,
                "{binary}"
            );
        }
    }
}
