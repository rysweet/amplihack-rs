//! Issue #3728: a credit (overflow) login is judged as a plan login is,
//! both as a target and while it is live.
//!
//! - A move onto a credit login (overflow-in off a plan login, a move off
//!   the API key, or a move between credit logins) takes only a credit login
//!   that [`takes`] the work: no per-model week at or above `--week-at`,
//!   model-limit records counted (#3706), unless every such week is a model
//!   `--overflow-ignores-model-week` names. This is the per-model ceiling
//!   plan targets meet (#3708).
//! - While the live login is a credit login, each cycle applies the plan
//!   login's tests to it ([`trigger`]): its session or week at a threshold,
//!   per-model weeks counted as above, or its projected session (#2211)
//!   reaching `--session-at`. At a threshold it is left for the best plan
//!   login with more room than it has ([`plan_ways`], the one ranking, those
//!   below `--session-at` first), else for the next credit login by tier
//!   that [`takes`] the work and whose session is [`below`] `--session-at`.
//!   Otherwise it stays, and the cycle says why.
//!
//! A failed live reading is left to the failed-probe rules. The rule reads
//! the readings the decision has and the settings; no clock and no I/O.

use super::super::decide::{Measured, Probed, Reading, Windows, needs_swap, target};
use super::super::settings::Settings;

/// Why a live credit login is to be left this cycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    /// Its session or week is at a threshold (`decide::needs_swap`).
    Threshold,
    /// Its session projected one interval ahead reaches `--session-at`.
    Projected,
}

/// Whether every per-model week of `w` at or above `--week-at` is a model
/// `--overflow-ignores-model-week` names, or none is.
fn models_room(s: &Settings, w: &Windows) -> bool {
    !w.model_week_reached(s.week_at)
        || w.ignored_model(s.week_at, s.overflow_ignores_model_week)
            .is_some()
}

/// The reading the tests judge: the session and all-models week alone when
/// every spent model week is a named model, else the reading as it is.
fn judged(s: &Settings, reading: Reading, w: &Windows) -> Reading {
    match w.ignored_model(s.week_at, s.overflow_ignores_model_week) {
        Some(_) => w.aggregate_reading(reading),
        None => reading,
    }
}

/// The session use of a credit login's reading, when it states one.
fn session(c: &Measured) -> Option<f64> {
    let window = c.windows.session.map(|w| w.used);
    match c.reading {
        Reading::Measured { session, .. } => Some(session),
        Reading::Exhausted { session, .. } => session.or(window),
        Reading::Failed => window,
    }
}

/// Whether the credit login `c` may take the work: no per-model week of its
/// reading at or above `--week-at`, or only named ones ([`models_room`]).
pub(in crate::commands::profile::rotate) fn takes(s: &Settings, c: &Measured) -> bool {
    models_room(s, &c.windows)
}

/// Whether the session of `c` is below `--session-at`. A reading that states
/// no session passes.
pub(in crate::commands::profile::rotate) fn below(s: &Settings, c: &Measured) -> bool {
    session(c).is_none_or(|u| u < f64::from(s.session_at))
}

/// Why the live credit login `live` is to be left this cycle, or `None`. A
/// failed reading gives `None`: the failed-probe rules decide on it.
/// `projected` is the live login's projected session use, when the cycle's
/// outlook (#2211) projected it.
pub fn trigger(s: &Settings, live: &Probed, projected: Option<f64>) -> Option<Trigger> {
    if live.reading == Reading::Failed {
        return None;
    }
    let reading = judged(s, live.reading, &live.windows);
    if !models_room(s, &live.windows) || (reading != Reading::Failed && needs_swap(s, &reading)) {
        return Some(Trigger::Threshold);
    }
    projected
        .filter(|p| *p >= f64::from(s.session_at))
        .map(|_| Trigger::Projected)
}

/// The plan targets a live credit login at a threshold may be left for:
/// those with [`models_room`]. The caller ranks them with a floor of more
/// room than the live login has ([`floor`]).
pub(super) fn plan_ways(s: &Settings, targets: &[Measured]) -> Vec<Measured> {
    targets
        .iter()
        .filter(|c| models_room(s, &c.windows))
        .cloned()
        .collect()
}

/// The least room now a plan target needs to relieve the live credit login
/// `live`: the one rule's relief floor on its judged reading, as for a login
/// with no room when a model week it uses is spent.
pub(super) fn floor(s: &Settings, live: &Probed) -> u16 {
    let reading = judged(s, live.reading, &live.windows);
    let spent = !models_room(s, &live.windows);
    target::relief_floor(target::live_room(&reading, spent), s.margin)
}

#[cfg(test)]
#[path = "tests_issue_3728_credit.rs"]
mod tests;
