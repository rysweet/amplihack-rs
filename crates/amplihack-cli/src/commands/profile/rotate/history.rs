//! Issue #1797 in the rotator: each measured cycle appends its kept probes
//! to `usage-history.jsonl`, and `rotate status` prints the `capacity:` line
//! from that history. Neither runs a probe, starts a process or holds the
//! rotate state lock.

use super::daemon::{DaemonState, current_state};
use super::gate_record;
use super::ledger::RotateState;
use super::log::Sink;
use super::observe::{Probes, Snap};
use super::self_record;
use super::settings::session_line_from_env;
use crate::commands::profile::auto_switch::kit::now;
use crate::commands::profile::capacity_summary::Line;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::usage_history::Spent;
use crate::commands::profile::{capacity_summary, capacity_weight, usage_cmd, usage_history};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::Path;

#[cfg(test)]
#[path = "tests_capacity_history.rs"]
mod tests;
#[cfg(test)]
#[path = "tests_issue_3717_status.rs"]
mod tests_issue_3717;
#[cfg(test)]
#[path = "tests_issue_3765_status.rs"]
mod tests_issue_3765_status;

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
/// reading (`usage_history::from_probes`). Issue #3860: `kept_above` holds
/// those it took for a week above the ceiling alone (`Extra::kept_above`),
/// which are not marked spent; the line records each from that reading
/// ([`kept_points`]).
pub fn record(
    root: &Path,
    out: &mut Sink,
    first: &Snap,
    probes: &Probes,
    spent: &BTreeMap<ProfileName, Spent>,
    kept_above: &[ProfileName],
    at: i64,
) {
    // Issue #2218: an excluded live login was not probed, so its synthetic
    // reading is never recorded.
    let live = first.measured_live();
    let unmeasured = first.unmeasured_plan();
    let platform = first.platform();
    let mut entry = usage_history::from_probes(at, live, probes, platform, &unmeasured, spent)
        .entry(usage_history::Writer::Rotate);
    kept_points(&mut entry, probes, kept_above, at);
    if let Err(e) = usage_history::append(root, &entry, now())
        && let Some(w) = e.warning()
    {
        out.emit(now(), &w);
    }
}

/// Issue #3860, review round 7: each login of `kept` whose probe is still the
/// reading a watch kept for a week above the ceiling (`carried`), taken no
/// later than `at`, as a point of `entry`, the cycle's own line, and not as
/// unknown. The reading stands for the login until one of its windows resets
/// (`spent_read.rs`), so `rotate status` counts the login from this line.
/// The point is the one the history records for that reading at the time it
/// was taken, which keeps that time.
fn kept_points(entry: &mut usage_history::Entry, probes: &Probes, kept: &[ProfileName], at: i64) {
    let (live, others) = probes;
    for (name, probe) in others.iter().filter(|(n, p)| p.carried && kept.contains(n)) {
        let Some(taken) = probe.observed_at.filter(|t| *t <= at) else {
            continue;
        };
        let one = (live.clone(), vec![(name.clone(), probe.clone())]);
        let own = usage_history::from_probes(taken, None, &one, None, &[], &BTreeMap::new());
        if let Some(point) = own.points.get(name.as_str()) {
            entry
                .profiles
                .insert(name.as_str().to_string(), point.clone());
            entry.unknown.retain(|n| n != name.as_str());
        }
    }
}

/// The `capacity:` line and the threshold and weights warnings. The newest
/// history entry is "now" for the figures and names the logins counted; the
/// entries before it give the rate and the older readings of the logins it
/// did not read (see [`capacity_summary::status`]). The session line is the
/// rotator's ([`session_line`]) and the weights come from the weights file. The ages
/// are measured at `now`. With no readable entry the line is `capacity: no
/// recorded cycle`, with the history's warning when it exists but was
/// refused.
pub fn capacity(root: &Path, now: i64) -> (String, Vec<String>) {
    match load(root, now) {
        Ok(h) => (
            capacity_summary::status_line(&h.newest, &h.earlier, &h.weights, h.line, now),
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
    line: Line,
    /// The session line and weights warnings.
    warnings: Vec<String>,
}

/// Reads the history, the exclude list, the weights file and the session
/// line ([`session_line`]) once; `Err` with the history's warning, if any, when no entry
/// can be read.
///
/// Issue #2218: profiles in the current exclude list are left out of the
/// figures, even where an older entry holds a reading or a spent mark for
/// them. The entries are read unchanged (D7); only the summary's copy leaves
/// them out.
fn load(root: &Path, now: i64) -> Result<History, Option<String>> {
    let rs = RotateState::new(root);
    load_with(root, now, current_state(&rs), &|k| std::env::var_os(k))
}

/// [`load`] with the rotator's state and the environment given.
fn load_with(
    root: &Path,
    now: i64,
    state: DaemonState,
    env: &dyn Fn(&str) -> Option<OsString>,
) -> Result<History, Option<String>> {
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
    let (line, warning) = session_line(root, state, env);
    let (weights, weight_warnings) = capacity_weight::load(root);
    Ok(History {
        newest,
        earlier: entries,
        weights,
        line,
        warnings: warning.into_iter().chain(weight_warnings).collect(),
    })
}

/// Issue #3765: the session line `rotate status` counts a login as usable
/// under, the one the rotator's targets need (`session_room::has_room`, rule
/// 1): below `--session-at` and at or below `--session-at` minus `--margin`.
/// A running rotator (`state`) gives its own `--session-at` from its gate
/// record (`gate.json`) and its `--margin` from its own record
/// (`rotator.json`), each when the record names its pid. The margin is kept
/// in `rotator.json`, which ignores unknown fields, so an older auto-switch
/// still reads `gate.json`. Otherwise the `AMPLIHACK_ROTATE_SESSION_AT` and
/// `AMPLIHACK_ROTATE_MARGIN` variables, or their defaults; an invalid one
/// gives its default and a warning, as does a running rotator's record that
/// is refused or holds a margin above 100. The `profile usage` variable plays
/// no part here.
fn session_line(
    root: &Path,
    state: DaemonState,
    env: &dyn Fn(&str) -> Option<OsString>,
) -> (Line, Vec<String>) {
    let ((at, at_warning), (margin, margin_warning)) = session_line_from_env(env);
    let DaemonState::Running(pid) = state else {
        let warnings = at_warning.into_iter().chain(margin_warning).collect();
        return (Line { at, margin }, warnings);
    };
    let rs = RotateState::new(root);
    let mut warnings = Vec::new();
    // A refused record leaves its value to the variable, so the count may
    // differ from the running rotator's: say so.
    let (at, at_warning) = match gate_record::load(&rs) {
        Ok(Some(r)) if r.pid == pid => (r.session_at, None),
        Ok(_) => (at, at_warning),
        Err(e) => {
            warnings.push(format!("{e}; counting under the rotator variables"));
            (at, at_warning)
        }
    };
    let (margin, margin_warning) = match self_record::load(&rs) {
        Ok(Some(r)) if r.pid == pid => match r.margin {
            Some(m) if m <= 100 => (m, None),
            Some(_) => {
                warnings.push(
                    "rotator record: margin out of range; counting under the rotator variables"
                        .to_string(),
                );
                (margin, margin_warning)
            }
            None => (margin, margin_warning),
        },
        Ok(_) => (margin, margin_warning),
        Err(e) => {
            warnings.push(format!("{e}; counting under the rotator variables"));
            (margin, margin_warning)
        }
    };
    warnings.extend(at_warning);
    warnings.extend(margin_warning);
    (Line { at, margin }, warnings)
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
    capacity_summary::status(&h.newest, &h.earlier, &h.weights, h.line).figures()
}

/// Issue #3765: [`capacity_figures`] with the rotator's state and the
/// environment given, so a test sets the session line without the process
/// environment.
#[cfg(test)]
pub fn capacity_figures_with(
    root: &Path,
    now: i64,
    state: DaemonState,
    env: &dyn Fn(&str) -> Option<OsString>,
) -> serde_json::Value {
    let h = load_with(root, now, state, env).expect("a recorded cycle");
    capacity_summary::status(&h.newest, &h.earlier, &h.weights, h.line).figures()
}
