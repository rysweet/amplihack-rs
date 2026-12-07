//! Issue #3689: the parts of the `per-token` and `overflow:` lines that name
//! the plan logins counted as not measured, and the line for an overflow
//! entry a spent model week alone would have made. Split from
//! `overflow_msg` for its line budget.

use crate::commands::profile::name::ProfileName;

/// The plan logins an `overflow:` line names: the earliest plan reset, the
/// eligible ones at or above `--session-at` (`no_plan_room`) and, issue
/// #3689, those counted as not measured.
pub type PlanNames<'a> = (Option<i64>, &'a [ProfileName], &'a [ProfileName]);

/// Issue #3689: how many plan logins were counted as not measured, with
/// their names.
pub fn not_measured(names: &[&ProfileName]) -> String {
    if names.is_empty() {
        return "0 not measured".to_string();
    }
    let list: Vec<&str> = names.iter().map(|n| n.as_str()).collect();
    format!("{} not measured ({})", names.len(), list.join(", "))
}

/// Issue #3689: the end of an `overflow:` line naming the plan logins counted
/// as not measured; empty when there are none.
pub(super) fn unread_names(unknown: &[ProfileName]) -> String {
    if unknown.is_empty() {
        return String::new();
    }
    let names: Vec<&ProfileName> = unknown.iter().collect();
    format!("; {}", not_measured(&names))
}

/// Issue #3689: a live plan login with room on its session and all-models
/// week stays off overflow, although its week for `model` is at or above
/// `--week-at`.
pub fn model_declined(live: Option<&ProfileName>, model: &str) -> String {
    let live = live.map_or("live", ProfileName::as_str);
    format!(
        "overflow: not entered for {live}; only its {model} week is at or above --week-at, \
         its all-models week and session have room"
    )
}

/// Issue #3689: the swap line's suffix when `way` names `to`, a plan login taken
/// ahead of overflow although its week for the named model is at or above
/// `--week-at`; empty otherwise.
pub fn model_way(way: Option<&(ProfileName, String)>, to: &ProfileName) -> String {
    let Some((_, model)) = way.filter(|(n, _)| n == to) else {
        return String::new();
    };
    format!(
        "; taken ahead of overflow: its session and all-models week have room, \
         its {model} week is at or above --week-at, so {model} sessions there will meet their limit"
    )
}
