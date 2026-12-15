//! Issue #3689: the parts of the `per-token` and `overflow:` lines that name
//! the plan logins counted as not measured, and the line for an overflow
//! entry a spent model week alone would have made. Split from
//! `overflow_msg` for its line budget.

use super::super::overflow::{Fallback, ServeWay, Unserving};
use crate::commands::profile::name::ProfileName;
use std::fmt;

/// The plan logins an `overflow:` line names: the earliest plan reset, the
/// eligible ones at or above `--session-at` (`no_plan_room`) and, issue
/// #3689, those counted as not measured.
pub type PlanNames<'a> = (Option<i64>, &'a [ProfileName], &'a [Unmeasured]);

/// Issue #3728, point 4: a plan login the cycle counts as not measured, and
/// why, when the cycle knows (`overflow_why`). It reads `name (why)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unmeasured {
    pub name: ProfileName,
    pub why: Option<String>,
}

impl From<ProfileName> for Unmeasured {
    fn from(name: ProfileName) -> Self {
        Self { name, why: None }
    }
}

impl fmt::Display for Unmeasured {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.why {
            Some(why) => write!(f, "{} ({why})", self.name),
            None => write!(f, "{}", self.name),
        }
    }
}

/// Issue #3689: how many plan logins were counted as not measured, with
/// their names.
pub fn not_measured<T: fmt::Display>(names: &[T]) -> String {
    if names.is_empty() {
        return "0 not measured".to_string();
    }
    let list: Vec<String> = names.iter().map(ToString::to_string).collect();
    format!("{} not measured ({})", names.len(), list.join(", "))
}

/// Issue #3689: the end of an `overflow:` line naming the plan logins counted
/// as not measured; empty when there are none.
pub(super) fn unread_names(unknown: &[Unmeasured]) -> String {
    if unknown.is_empty() {
        return String::new();
    }
    format!("; {}", not_measured(unknown))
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

/// Issue #3885: a move off the live login due because a spent week of a
/// model `--overflow-ignores-model-week` names still counts, each with
/// whether a step limit record or `--models` made it count. Names no login.
pub fn model_counted(models: &[(String, bool)]) -> String {
    let why = |recorded: bool| {
        if recorded {
            "step limit recorded"
        } else {
            "listed in --models"
        }
    };
    let models: Vec<String> = models
        .iter()
        .map(|(m, recorded)| format!("{m} ({})", why(*recorded)))
        .collect();
    format!(
        "move due: the {} week counts although --overflow-ignores-model-week names it",
        models.join(", ")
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

/// Issue #3728, point 2: the `overflow:` line of every cycle that stays on
/// the credit login `live`. It says why: `spent` when the login is at a
/// threshold or blocked and no login has room, else that it is below its
/// thresholds; then the plan logins passed over, with why each was not
/// measured, and the earliest plan reset.
pub fn stay_on_credit(
    live: &ProfileName,
    spent: bool,
    (at, near, unknown): PlanNames<'_>,
) -> String {
    let why = if spent {
        "at a threshold, no login with room"
    } else {
        "below its thresholds"
    };
    let (plan, reset) = (super::no_plan_room(near), super::reset(at));
    let unread = unread_names(unknown);
    format!("overflow: staying on {live}; {why}; {plan}, next plan reset {reset}{unread}")
}

/// Issue #3758: the swap line's suffix when `way` names `to`, a plan login
/// taken without session room by the margin off a live login that cannot
/// serve; it names the live login's state and the fallback taken. Empty
/// otherwise: when the freshness gate's re-read moves the swap to another
/// login, the fallback did not choose that login, so its line has no
/// suffix.
pub fn serve_way(way: Option<&ServeWay>, to: &ProfileName) -> String {
    let Some(way) = way.filter(|w| &w.to == to) else {
        return String::new();
    };
    let live = match way.live {
        Unserving::CreditCannotSpend => "the live credit login cannot spend",
        Unserving::KeyBlocked => "the live API key is blocked",
    };
    let fallback = match way.fallback {
        Fallback::BelowFull => "the best plan login below 100% of both windows",
        Fallback::RegainsFirst => "no plan login is below 100%, so the one that regains first",
    };
    format!("; taken without session room by the margin: {live}; {fallback}")
}
