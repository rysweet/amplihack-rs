//! Issue #3869: the start warnings for the time-limit settings that no
//! longer have any effect. `amplihack recipe run` sets no time limit on a run
//! or a step.

use std::path::Path;

/// Issue #3869: this variable has no effect. Its name stays only for the
/// start warning and so the runner's environment never carries it.
pub(crate) const RECIPE_RUNNER_TIMEOUT_ENV: &str = "AMPLIHACK_RECIPE_RUNNER_TIMEOUT_SECS";

/// Issue #3869: `AMPLIHACK_RECIPE_RUNNER_TIMEOUT_SECS` has no effect. When
/// it is present (any value, empty or not UTF-8 included), writes one line to
/// `out` that names it and says so. `amplihack recipe run` sets no time limit
/// on a run or a step.
pub(crate) fn warn_if_runner_limit_set(out: &mut dyn std::io::Write) {
    if std::env::var_os(RECIPE_RUNNER_TIMEOUT_ENV).is_some() {
        let _ = writeln!(
            out,
            "amplihack: warning: {RECIPE_RUNNER_TIMEOUT_ENV} has no effect and is ignored; \
             amplihack recipe run sets no time limit on a run or a step (issue #3869)"
        );
    }
}

/// The variable `--step-timeout` sets for the runner.
pub(crate) const STEP_TIMEOUT_ENV: &str = "AMPLIHACK_STEP_TIMEOUT";

/// Issue #3869: `--step-timeout`, `AMPLIHACK_STEP_TIMEOUT` and
/// `recipe.step_timeout` have no effect: the runner only records the value,
/// and it is started with `--timeout-action report`. When any of them is set
/// (`flag`, a non-empty variable, or the key in the configuration that applies
/// to `working`), writes one line to `out` that says so.
pub(crate) fn warn_if_step_timeout_set(
    flag: Option<u64>,
    working: Option<&Path>,
    out: &mut dyn std::io::Write,
) {
    let set = flag.is_some()
        || std::env::var_os(STEP_TIMEOUT_ENV).is_some_and(|value| !value.is_empty())
        || working
            .and_then(crate::user_config::recipe_step_timeout)
            .is_some();
    if set {
        let _ = writeln!(
            out,
            "amplihack: warning: --step-timeout, {STEP_TIMEOUT_ENV} and recipe.step_timeout \
             have no effect; amplihack recipe run sets no time limit on a run or a step \
             (issue #3869)"
        );
    }
}
