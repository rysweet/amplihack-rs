//! Issue #3987: whether the live login has no room although this cycle's
//! read of it failed, for the credit fallback hook (`credit_fallback_hook`).
//!
//! A failed live read leaves the live login's room unknown
//! (`LiveRoom::Failed`), and the hook does not spend credits on a guess.
//! But a login that has just met a limit often answers its next read with
//! HTTP 429. What the rotator already knows of it then still shows no room:
//!
//! - Its last good reading is full ([`full`]): the session at 100% in a
//!   window still open, the all-models week at 100%, or the week of a model
//!   the host counts at 100%, each with its reset unknown or still ahead.
//!   A model week counts when `--models` names the model (every model when
//!   it is empty) and `--overflow-ignores-model-week` does not (#3885).
//! - A step limit record for the login stands ([`recorded`]): the test
//!   `model_limit::apply` uses on a good read, with the records `--models`
//!   counts (`ModelLimits::counted`), and not for a model that
//!   `--overflow-ignores-model-week` names.
//!
//! Either is evidence of no room ([`Evidence`]). Without either, the room
//! stays unknown and the hook keeps today's line. Pure: no clock, no file;
//! the cycle gives the last reading and the records.

use super::super::fresh::live::Point;
use super::super::ledger::model_limit::{ModelLimits, measured};
use super::super::log::timestamp;
use super::Settings;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::usage_parse::UsageWindow;
use amplihack_utils::limit_model::LimitModel;

/// Why the live login has no room although its read failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Evidence {
    /// Its last good reading shows its session full.
    Session,
    /// Its last good reading shows its all-models week full.
    Week,
    /// Its last good reading shows the week of this model full.
    ModelWeek(LimitModel),
    /// A step limit record for this model stands until this time.
    Limit(LimitModel, i64),
}

impl Evidence {
    /// The clause the hook adds to its taken line. Closed-set words only.
    pub fn clause(self) -> String {
        let full = "; the live login's read failed and its last reading shows its";
        match self {
            Self::Session => format!("{full} session full"),
            Self::Week => format!("{full} week full"),
            Self::ModelWeek(m) => format!("{full} {} week full", m.noun()),
            Self::Limit(m, until) => format!(
                "; the live login's read failed and it hit its {} limit until {}",
                m.noun(),
                timestamp(until)
            ),
        }
    }
}

/// Whether the model `m`'s week counts for the host's room.
pub(in crate::commands::profile::rotate) fn counts(s: &Settings, m: LimitModel) -> bool {
    s.models.counts_week(m.noun()) && !s.overflow_ignores_model_week.contains(m.noun())
}

/// What the last good reading `p` of the live login shows full at `t`, if
/// anything. The caller gives a point whose session window is open at `t`
/// (`live_stored::last_reading`: the stored reading in `usage.json`, the
/// series' last point, else the usage history's).
pub fn full(s: &Settings, p: &Point, t: i64) -> Option<Evidence> {
    let ahead = |r: Option<i64>| r.is_none_or(|r| r > t);
    if p.session >= 100.0 && p.open_at(t) {
        return Some(Evidence::Session);
    }
    if p.weeks
        .all
        .is_some_and(|f| f.used >= 100.0 && ahead(f.resets))
    {
        return Some(Evidence::Week);
    }
    let models = LimitModel::ALL.into_iter().zip(p.weeks.models);
    models
        .filter(|(m, _)| counts(s, *m))
        .find(|(_, f)| f.is_some_and(|f| f.used >= 100.0 && ahead(f.resets)))
        .map(|(m, _)| Evidence::ModelWeek(m))
}

/// The first step limit record of `live` that stands at `t` and counts for
/// the host, judged on `weeks`, the live probe's per-model weeks.
pub fn recorded(
    s: &Settings,
    limits: &ModelLimits,
    live: &ProfileName,
    weeks: &[UsageWindow],
    t: i64,
) -> Option<Evidence> {
    let limits = limits.counted(s.models);
    let weeks = measured(&limits, live.as_str(), weeks);
    let found = limits
        .of_login(live.as_str())
        .filter(|(m, _)| !s.overflow_ignores_model_week.contains(m.noun()))
        .find(|(m, rec)| rec.stands(*m, t, (&weeks, s.week_at)));
    found.map(|(m, rec)| Evidence::Limit(m, rec.until))
}

/// The evidence that the live login has no room after a failed read: its
/// last good reading `last` first, then its standing records.
pub fn judge(
    s: &Settings,
    last: Option<&Point>,
    limits: Option<&ModelLimits>,
    live: &ProfileName,
    weeks: &[UsageWindow],
    t: i64,
) -> Option<Evidence> {
    let by_reading = last.and_then(|p| full(s, p, t));
    by_reading.or_else(|| recorded(s, limits?, live, weeks, t))
}

#[cfg(test)]
#[path = "tests_issue_3987_evidence.rs"]
mod tests_issue_3987_evidence;
