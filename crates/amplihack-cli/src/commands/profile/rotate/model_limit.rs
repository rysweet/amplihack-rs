//! Issue #3706: a step's limit on one model, recorded per login and model.
//!
//! A login with no allowance for a model reports no week for it, so the
//! per-model rule of #3689 cannot see that it has no room: every step on
//! that model meets a limit at once and waits, while the rotator keeps the
//! login live. The step is the only witness. It records the limit here, in
//! the rotate ledger's `model_limits`, until the reset its message stated,
//! held to seven days, or for seven days when it stated none.
//!
//! A record keeps no login out (#3537 stands): the login keeps its session
//! and all-models room and every other model. While a record stands, the login's per-model
//! weeks present the model as a week at 100% ending at the record's end
//! ([`apply`]), after the model evidence of #3689 is merged, so every rule
//! that already reads a spent model week reads it the same way: a swap off
//! the live login, a target ranked behind those with room, and
//! `--overflow-ignores-model-week`. The added week is never kept as a
//! measured one ([`measured`]).
//!
//! A record stands at `now` while `at <= now < until`, and until a reading of
//! its login taken after `at` shows a week labelled with its model below
//! `--week-at`: the login's owner can have its allowance reset before the end
//! the message stated (issue #4031). A credit login's record with a stated
//! end is not ended by a reading (#3768). Standing is judged when the record
//! is read; there is no timer. The cycle removes records that have ended,
//! under its lock ([`prune`]).
//!
//! The map holds profile names, model nouns and epoch seconds only.

use super::super::decide::{Probed, Reading, Windows};
use super::super::log::{Sink, msg};
use super::super::settings::HostModels;
use super::{MAX_RECORD_SECS, RotateLedger};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::usage_parse::UsageWindow;
use amplihack_utils::limit_model::LimitModel;
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// The most records a ledger holds, across every login. They are counted
/// in the ledger's size limit, `MAX_STATE` in `ledger_bound.rs` (#3887).
pub const MAX_MODEL_LIMITS: usize = 64;
/// The longest a record lasts: per-model limits are weekly windows, and a
/// forged message must not hold a login without room for longer.
pub const MODEL_LIMIT_SECS: i64 = 7 * 86_400;
/// Why a record was not written when the cap is met. A fixed string, as the
/// other reasons are.
pub const TOO_MANY_MODELS: &str = "too many model limits";

/// One record: when the step met the limit, when the record ends, and
/// whether the message stated the reset it ends at. Issue #3768: `credit`
/// marks a record a step wrote for a credit login. It is written only when
/// set, so a reader that does not know it reads the record as before. Such
/// a reader judges it against [`MODEL_LIMIT_SECS`] and drops a credit
/// record that runs longer, which the changelog states under Upgrade.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelLimit {
    pub at: i64,
    pub until: i64,
    #[serde(default)]
    pub stated: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub credit: bool,
}

impl ModelLimit {
    /// Recorded at a positive time, ending after it and within
    /// [`MODEL_LIMIT_SECS`] of it, or, for a credit login's record (#3768),
    /// within the span the loader accepts for a record ([`MAX_RECORD_SECS`]).
    pub fn valid(&self) -> bool {
        let span = if self.credit {
            MAX_RECORD_SECS
        } else {
            MODEL_LIMIT_SECS
        };
        self.at > 0
            && self.at < self.until
            && self
                .at
                .checked_add(span)
                .is_some_and(|max| self.until <= max)
    }

    /// Whether `now` is within this record's time, whatever its login reads.
    pub fn open_at(&self, now: i64) -> bool {
        self.at <= now && now < self.until
    }

    /// Whether this record for `model` stands at `now`, judged on `windows`,
    /// the measured per-model weeks of its login, against `--week-at`.
    pub fn stands(&self, model: LimitModel, now: i64, (windows, week_at): Weeks<'_>) -> bool {
        self.open_at(now) && !self.ended_by(model, (windows, week_at))
    }

    /// Whether a week in `windows` for `model`, read after `at`, is below
    /// `week_at` and so ends this record (module documentation).
    fn ended_by(&self, model: LimitModel, (windows, week_at): Weeks<'_>) -> bool {
        let ends = |w: &UsageWindow| {
            LimitModel::parse(&w.label) == Some(model)
                && w.observed_at.is_some_and(|seen| seen > self.at)
                && w.used_percentage < f64::from(week_at)
        };
        !(self.credit && self.stated) && windows.iter().any(ends)
    }

    /// Whether `w` is the week [`apply`] added for this record.
    pub(in crate::commands::profile::rotate) fn added(
        &self,
        model: LimitModel,
        w: &UsageWindow,
    ) -> bool {
        LimitModel::parse(&w.label) == Some(model)
            && w.used_percentage == 100.0
            && w.resets_text.is_none()
            && w.resets_at == Some(self.until)
            && w.observed_at == Some(self.at)
    }
}

/// A login's measured per-model weeks, and the `--week-at` they are held to.
pub type Weeks<'a> = (&'a [UsageWindow], u8);

/// The records by login, then by model noun. Entries that are not valid are
/// dropped when the ledger loads, never refusing it, so a ledger an older or
/// damaged writer left still loads.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct ModelLimits(BTreeMap<String, BTreeMap<String, ModelLimit>>);

impl<'de> Deserialize<'de> for ModelLimits {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let serde_json::Value::Object(logins) = serde_json::Value::deserialize(d)? else {
            return Ok(Self::default());
        };
        let mut out = Self::default();
        for (login, models) in logins {
            let (Ok(login), serde_json::Value::Object(models)) =
                (ProfileName::parse(&login), models)
            else {
                continue;
            };
            for (word, rec) in models {
                let model = LimitModel::parse(&word);
                let rec = serde_json::from_value::<ModelLimit>(rec).ok();
                if let (Some(model), Some(rec)) = (model, rec.filter(ModelLimit::valid)) {
                    out.insert(login.as_str(), model, rec);
                }
            }
        }
        Ok(out)
    }
}

impl ModelLimits {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// How many records there are, across every login.
    pub fn len(&self) -> usize {
        self.0.values().map(BTreeMap::len).sum()
    }

    /// The record for `login` and `model`, standing or not.
    pub fn get(&self, login: &str, model: LimitModel) -> Option<&ModelLimit> {
        self.0.get(login)?.get(model.noun())
    }

    /// Every record of `login`, with its model.
    pub fn of_login(&self, login: &str) -> impl Iterator<Item = (LimitModel, &ModelLimit)> {
        self.0
            .get(login)
            .into_iter()
            .flatten()
            .filter_map(|(word, rec)| Some((LimitModel::parse(word)?, rec)))
    }

    /// Every record, by login and model.
    pub fn all(&self) -> impl Iterator<Item = (&str, LimitModel, &ModelLimit)> {
        self.0.iter().flat_map(|(login, models)| {
            models.iter().filter_map(move |(word, rec)| {
                Some((login.as_str(), LimitModel::parse(word)?, rec))
            })
        })
    }

    fn insert(&mut self, login: &str, model: LimitModel, rec: ModelLimit) {
        self.0
            .entry(login.to_string())
            .or_default()
            .insert(model.noun().to_string(), rec);
    }

    pub(crate) fn remove(&mut self, login: &str, model: LimitModel) {
        if let Some(models) = self.0.get_mut(login) {
            models.remove(model.noun());
            if models.is_empty() {
                self.0.remove(login);
            }
        }
    }

    /// Removes the records whose end is at or before `now`.
    pub fn prune_expired(&mut self, now: i64) {
        for models in self.0.values_mut() {
            models.retain(|_, rec| now < rec.until);
        }
        self.0.retain(|_, models| !models.is_empty());
    }

    /// The records not yet ended at `now`, for the watch loop's comparison.
    pub fn in_force(&self, now: i64) -> Vec<(&str, LimitModel, &ModelLimit)> {
        self.all().filter(|(_, _, rec)| now < rec.until).collect()
    }

    /// Issue #3818: the records that count as a spent week on a host whose
    /// sessions use `models` (`--models`): every record when the setting is
    /// empty, as before, and otherwise only those whose model it names. A
    /// record for another model keeps its login from that model only, so it
    /// serves this host. Plan and credit records alike.
    pub fn counted(&self, models: HostModels) -> ModelLimits {
        if models.is_empty() {
            return self.clone();
        }
        let mut out = Self::default();
        for (login, model, rec) in self.all().filter(|(_, m, _)| models.contains(*m)) {
            out.insert(login, model, *rec);
        }
        out
    }
}

/// Steps 5 and 6 of a step's write, shared with the rotator's hand-off path:
/// prune ended records at `now`, keep a record already held for `login` and
/// `model` as it is (never extended, never logged twice), and meet the cap
/// before the insert. `Ok(true)` inserted it.
pub fn insert(
    l: &mut RotateLedger,
    login: &ProfileName,
    model: LimitModel,
    rec: ModelLimit,
    now: i64,
) -> Result<bool, &'static str> {
    l.model_limits.prune_expired(now);
    if l.model_limits.get(login.as_str(), model).is_some() {
        return Ok(false);
    }
    if l.model_limits.len() >= MAX_MODEL_LIMITS {
        return Err(TOO_MANY_MODELS);
    }
    l.model_limits.insert(login.as_str(), model, rec);
    Ok(true)
}

/// `windows` without the weeks [`apply`] added for `login`'s records: the
/// per-model weeks as measured. What is kept as evidence, judged for
/// contradiction or merged again starts from these.
pub fn measured(limits: &ModelLimits, login: &str, windows: &[UsageWindow]) -> Vec<UsageWindow> {
    windows
        .iter()
        .filter(|w| !limits.of_login(login).any(|(m, rec)| rec.added(m, w)))
        .cloned()
        .collect()
}

/// The weeks to add for `login`'s records standing at `now`, beside its
/// measured weeks `windows`: one week at 100% for each model the login has
/// no measured week at or above 100% for, labelled as the login's own week
/// for that model when it has one (matched without regard to case), or with
/// the model's noun. The higher figure decides, so a measured spent week is
/// left to stand for itself.
pub fn added(
    limits: &ModelLimits,
    login: &str,
    (windows, week_at): Weeks<'_>,
    now: i64,
) -> Vec<UsageWindow> {
    let mut out = Vec::new();
    for (model, rec) in limits.of_login(login) {
        if !rec.stands(model, now, (windows, week_at)) {
            continue;
        }
        let same: Vec<&UsageWindow> = windows
            .iter()
            .filter(|w| LimitModel::parse(&w.label) == Some(model))
            .collect();
        if same.iter().any(|w| w.used_percentage >= 100.0) {
            continue;
        }
        out.push(UsageWindow {
            label: same.first().map_or(model.noun(), |w| &w.label).to_string(),
            used_percentage: 100.0,
            resets_text: None,
            resets_at: Some(rec.until),
            observed_at: Some(rec.at),
        });
    }
    out
}

/// Issue #3714: the records of `login` whose week [`apply`] added is in
/// `windows`, each with its model and end, in model order, so a line can
/// name the records a reading carries.
pub fn shown(limits: &ModelLimits, login: &str, windows: &[UsageWindow]) -> Vec<(LimitModel, i64)> {
    limits
        .of_login(login)
        .filter(|(m, rec)| windows.iter().any(|w| rec.added(*m, w)))
        .map(|(m, rec)| (m, rec.until))
        .collect()
}

/// Removes the weeks [`apply`] added to `probe` for `login`, so the model
/// evidence is merged from what was measured. A probe with none is left as
/// it is.
pub fn strip(probe: &mut Probed, limits: &ModelLimits, login: &ProfileName) {
    let kept = measured(limits, login.as_str(), &probe.windows.week_models);
    if kept.len() != probe.windows.week_models.len() {
        probe.set_model_weeks(kept);
    }
}

/// Presents each record of a login standing at `now` in its `probe` as a week
/// at 100% ([`added`]); `by` is the login and `--week-at`. A failed, unknown or
/// still-running probe is left as it is: the record never turns a reading the
/// rotator could not take into one with no room. Applying it again gives the
/// same probe.
pub fn apply(probe: &mut Probed, limits: &ModelLimits, by: (&ProfileName, u8), now: i64) {
    let (login, week_at) = by;
    if probe.reading == Reading::Failed || probe.unknown || probe.still_running {
        return;
    }
    let kept = measured(limits, login.as_str(), &probe.windows.week_models);
    let more = added(limits, login.as_str(), (&kept, week_at), now);
    if more.is_empty() && kept.len() == probe.windows.week_models.len() {
        return;
    }
    probe.set_model_weeks(kept.into_iter().chain(more).collect());
}

/// Under the cycle's lock, before it saves the ledger: removes every record
/// that has ended at `t`, by time or by a reading in `read` (the readings the
/// cycle decided on), with one line on `out` for each a reading ended. `true`
/// when one was removed, so the cycle saves the ledger before any swap
/// reloads it.
pub fn prune<'a>(
    l: &mut RotateLedger,
    read: impl Iterator<Item = (&'a ProfileName, &'a Probed)>,
    (t, week_at): (i64, u8),
    out: &mut Sink,
) -> bool {
    let before = l.model_limits.len();
    for (name, probe) in read {
        let windows = measured(&l.model_limits, name.as_str(), &probe.windows.week_models);
        let gone: Vec<LimitModel> = l
            .model_limits
            .of_login(name.as_str())
            .filter(|(m, rec)| t < rec.until && rec.ended_by(*m, (&windows, week_at)))
            .map(|(m, _)| m)
            .collect();
        for model in gone {
            l.model_limits.remove(name.as_str(), model);
            out.emit(t, &msg::model_limit_week_seen(name, model));
        }
    }
    l.model_limits.prune_expired(t);
    l.model_limits.len() != before
}

/// The models the login `to`, made live by a swap at `now`, has no room for,
/// as sorted nouns for the swap record: a measured week labelled as a model
/// at or above `week_at` whose reset is ahead, or a standing record.
/// `windows` are its probe's windows from the cycle, if it was read.
pub fn no_room_models(
    l: &RotateLedger,
    to: &ProfileName,
    windows: Option<&Windows>,
    week_at: u8,
    now: i64,
) -> Vec<String> {
    let limits = &l.model_limits;
    let weeks = windows.map_or(&[][..], |w| w.week_models.as_slice());
    let weeks = measured(limits, to.as_str(), weeks);
    let spent = weeks.iter().filter_map(|w| {
        let full = w.used_percentage >= f64::from(week_at) && w.resets_at.is_some_and(|r| r > now);
        LimitModel::parse(&w.label).filter(|_| full)
    });
    let recorded = limits
        .of_login(to.as_str())
        .filter(|(m, rec)| rec.stands(*m, now, (&weeks, week_at)))
        .map(|(m, _)| m);
    let models: BTreeSet<LimitModel> = spent.chain(recorded).collect();
    models.into_iter().map(|m| m.noun().to_string()).collect()
}

#[cfg(test)]
#[path = "tests_issue_3706_record.rs"]
mod tests_issue_3706_record;

#[cfg(test)]
#[path = "tests_issue_3768_record.rs"]
mod tests_issue_3768_record;
