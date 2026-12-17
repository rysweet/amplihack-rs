//! Issue #3819: a Gemini run turns off the recipe runner's own retry of a
//! step that failed on a rate limit.
//!
//! recipe-runner-rs retries a failed agent step whose output contains `429`,
//! `rate limit`, `reset in` or `too many requests`, waiting 60s, then 120s,
//! and so on up to 600s, five times by default. Gemini CLI 0.74.0 has
//! already retried a 429 itself before it reports a stop, and its report
//! carries the status as `"code": 429` (see
//! `launch/fixtures/gemini-json-output-0.74.0.ts.txt`). Every Gemini quota
//! stop would therefore be relaunched five more times over about 25 minutes
//! before amplihack's limit line reached the run's verdict, and the goal
//! loop's limit wait.
//!
//! So a run whose agent binary is `gemini` sets
//! `AMPLIHACK_RATELIMIT_MAX_RETRIES=0` for the runner, unless the operator
//! set it: the step fails on its first stop and the limit line decides what
//! happens next.

/// The runner's variable for its rate-limit retry count.
pub(crate) const RUNNER_RETRIES_ENV: &str = "AMPLIHACK_RATELIMIT_MAX_RETRIES";

/// The value to set [`RUNNER_RETRIES_ENV`] to for a run of `agent_binary`,
/// or `None` to leave it as it is. `operator_set` says whether this
/// process's environment already names it.
pub(crate) fn runner_retries(agent_binary: &str, operator_set: bool) -> Option<&'static str> {
    (agent_binary == "gemini" && !operator_set).then_some("0")
}

#[cfg(test)]
mod tests {
    use super::runner_retries;

    #[test]
    fn a_gemini_run_turns_the_runners_rate_limit_retry_off() {
        assert_eq!(runner_retries("gemini", false), Some("0"));
    }

    #[test]
    fn an_operators_own_setting_is_kept() {
        assert_eq!(runner_retries("gemini", true), None);
    }

    #[test]
    fn other_agent_binaries_keep_the_runners_retry() {
        for binary in ["claude", "codex", "copilot", "amplifier"] {
            assert_eq!(runner_retries(binary, false), None, "{binary}");
        }
    }
}
