//! A check with a conclusion and a completion time is finished, whatever its
//! status says (#3628, #4090). `gh pr checks` reports no conclusion for it, so
//! the head's rollup is read and matched by the check's link.

use anyhow::{Context, Result, bail};
use serde_json::Value;

use super::{CheckEntry, CheckState, ChecksResult, GhRunner, map_check_state, run_gh_with_retry};

/// `checks` with each stuck entry given the state of its conclusion.
pub(super) fn settle(
    runner: &dyn GhRunner,
    pr_num: &str,
    checks: ChecksResult,
) -> Result<ChecksResult> {
    let args = ["pr", "view", pr_num, "--json", "statusCheckRollup"];
    let output = run_gh_with_retry(runner, &args).context("failed to fetch the check rollup")?;
    if !output.success {
        bail!("gh pr view returned an error: {}", output.stderr.trim());
    }
    let rollup: Value =
        serde_json::from_str(&output.stdout).context("failed to parse the check rollup")?;
    let rows = rollup["statusCheckRollup"]
        .as_array()
        .context("the check rollup is not a list")?;
    let mut entries = checks.entries;
    for entry in entries.iter_mut().filter(|e| e.stuck) {
        let conclusion = rows
            .iter()
            .find(|row| row["detailsUrl"].as_str() == Some(entry.detail_url.as_str()))
            .and_then(|row| row["conclusion"].as_str())
            .unwrap_or_default();
        entry.state = match conclusion {
            "CANCELLED" | "TIMED_OUT" | "ACTION_REQUIRED" | "STARTUP_FAILURE" => CheckState::Fail,
            other => map_check_state(other),
        };
    }
    Ok(summarise(entries))
}

/// The totals of a set of checks.
pub(super) fn summarise(entries: Vec<CheckEntry>) -> ChecksResult {
    let has_failures = entries.iter().any(|e| e.state == CheckState::Fail);
    let has_pending = entries.iter().any(|e| e.state == CheckState::Pending);
    let all_passed = !has_failures && !has_pending;

    ChecksResult {
        entries,
        all_passed,
        has_failures,
        has_pending,
    }
}
