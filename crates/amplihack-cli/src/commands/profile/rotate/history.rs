//! Issue #1797 in the rotator: each measured cycle appends its kept probes
//! to `usage-history.jsonl`, and `rotate status` prints the `capacity:` line
//! from that history. Neither runs a probe, starts a process or holds the
//! rotate state lock.

use super::log::Sink;
use super::observe::{Probes, Snap};
use crate::commands::profile::auto_switch::kit::now;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::usage_history::Spent;
use crate::commands::profile::{capacity_summary, capacity_weight, usage_cmd, usage_history};
use std::collections::BTreeMap;
use std::path::Path;

#[cfg(test)]
#[path = "tests_capacity_history.rs"]
mod tests;
#[cfg(test)]
#[path = "tests_issue_3717_status.rs"]
mod tests_issue_3717;

/// Appends the cycle's probes, measured at `at`, to the usage history. The
/// live probe is recorded only under a profile whose login is identified as
/// live; a hand-changed or unowned login is left out, and so is the API-key
/// profile. `usage_history::append` applies the recording rules (a trusted
/// root, a private `.auto-switch.d` and no credential variable), so nothing
/// is written while a credential variable is set. A line that cannot be
/// written puts one fixed line in the rotate log and never fails the cycle.
///
/// Issue #3717: `spent` holds the logins the cycle took from a kept reading
/// that shows a week spent until a stated reset (`Extra::spent`); each is
/// recorded under the line's `spent` key while its probe is still that kept
/// reading (`usage_history::from_probes`).
pub fn record(
    root: &Path,
    out: &mut Sink,
    first: &Snap,
    probes: &Probes,
    spent: &BTreeMap<ProfileName, Spent>,
    at: i64,
) {
    // Issue #2218: an excluded live login was not probed, so its synthetic
    // reading is never recorded.
    let live = first.measured_live();
    let unmeasured = first.unmeasured_plan();
    let platform = first.platform();
    let entry = usage_history::from_probes(at, live, probes, platform, &unmeasured, spent)
        .entry(usage_history::Writer::Rotate);
    if let Err(e) = usage_history::append(root, &entry, now())
        && let Some(w) = e.warning()
    {
        out.emit(now(), &w);
    }
}

/// The `capacity:` line and the threshold and weights warnings. The newest
/// history entry is "now" for the figures and names the logins counted; the
/// entries before it give the rate and the older readings of the logins it
/// did not read (see [`capacity_summary::status`]). The threshold comes
/// from the variable alone and the weights from the weights file. The ages
/// are measured at `now`. With no readable entry the line is `capacity: no
/// recorded cycle`, with the history's warning when it exists but was
/// refused.
pub fn capacity(root: &Path, now: i64) -> (String, Vec<String>) {
    match load(root, now) {
        Ok(h) => (
            capacity_summary::status_line(&h.newest, &h.earlier, &h.weights, h.threshold, now),
            h.warnings,
        ),
        Err(refused) => (
            "capacity: no recorded cycle".to_string(),
            refused.into_iter().collect(),
        ),
    }
}

/// What the `capacity:` line is worked out from.
struct History {
    /// The newest entry, "now".
    newest: usage_history::Entry,
    /// The entries before it, oldest first.
    earlier: Vec<usage_history::Entry>,
    weights: capacity_weight::Weights,
    threshold: u8,
    /// The threshold and weights warnings.
    warnings: Vec<String>,
}

/// Reads the history, the exclude list, the weights file and the threshold
/// variable once; `Err` with the history's warning, if any, when no entry
/// can be read.
///
/// Issue #2218: profiles in the current exclude list are left out of the
/// figures, even where an older entry holds a reading or a spent mark for
/// them. The entries are read unchanged (D7); only the summary's copy leaves
/// them out.
fn load(root: &Path, now: i64) -> Result<History, Option<String>> {
    // One read: the newest entry is "now", the rest are the history.
    let (mut entries, refused) = usage_history::read_all(root, now);
    // An unknown list (`Err`) leaves every profile out (issue #2218).
    let excluded = usage_cmd::exclude_list(root, |_| {}).ok();
    if excluded.as_ref().is_none_or(|l| !l.is_empty()) {
        let is_excluded = |n: &str| {
            excluded
                .as_ref()
                .is_none_or(|l| l.iter().any(|x| x.as_str() == n))
        };
        for e in &mut entries {
            e.profiles.retain(|n, _| !is_excluded(n));
            e.unknown.retain(|n| !is_excluded(n));
            e.spent.retain(|n, _| !is_excluded(n));
        }
    }
    let newest = entries.pop().ok_or(refused)?;
    let env = std::env::var_os(capacity_weight::ENV);
    let (threshold, warning) = capacity_weight::usable_threshold(None, env.as_deref());
    let (weights, weight_warnings) = capacity_weight::load(root);
    Ok(History {
        newest,
        earlier: entries,
        weights,
        threshold,
        warnings: warning.into_iter().chain(weight_warnings).collect(),
    })
}

/// The `capacity:` line of `rotate status` alone, without its warnings.
#[cfg(test)]
pub fn capacity_line(root: &Path, now: i64) -> String {
    capacity(root, now).0
}

/// Issue #3717: the figures of the `capacity:` line, as
/// `capacity_summary::Status::figures` gives them, for tests that check
/// figures rather than wording.
#[cfg(test)]
pub fn capacity_figures(root: &Path, now: i64) -> serde_json::Value {
    let h = load(root, now).expect("a recorded cycle");
    capacity_summary::status(&h.newest, &h.earlier, &h.weights, h.threshold).figures()
}
