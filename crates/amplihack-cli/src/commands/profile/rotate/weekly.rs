//! Weekly decision figures, independent of the all-models reset window.

use super::super::settings::{HostModels, ModelSet};
use super::{Probed, Reading, Win, Windows};
use crate::commands::profile::usage_parse::{UsageReport, UsageWindow};

/// Which account supplied a rotator probe's model windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelAccount {
    Verified([u8; 32]),
    Unverified,
}

/// The largest weekly percentage and its origin. `None` means all models.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DecidingWeek<'a> {
    pub used: f64,
    pub model: Option<&'a str>,
}

impl Windows {
    pub fn from_report(r: &UsageReport) -> Self {
        let win = |w: &UsageWindow| Win {
            used: w.used_percentage,
            resets_at: w.resets_at,
        };
        Self {
            session: r.session.as_ref().map(win),
            week: r.week_all.as_ref().map(win),
            week_models: r.week_models.clone(),
            model_account: None,
            no_session_limit: !r.session_limit,
        }
    }

    /// Equal maxima prefer all models, then model labels in byte order.
    pub fn deciding_week(&self) -> Option<DecidingWeek<'_>> {
        let mut deciding = self.week.map(|w| DecidingWeek {
            used: w.used,
            model: None,
        });
        for w in &self.week_models {
            if deciding.is_none_or(|d| {
                w.used_percentage > d.used
                    || (w.used_percentage == d.used
                        && d.model.is_some_and(|m| w.label.as_str() < m))
            }) {
                deciding = Some(DecidingWeek {
                    used: w.used_percentage,
                    model: Some(&w.label),
                });
            }
        }
        deciding
    }

    pub fn model_week_reached(&self, week_at: u8) -> bool {
        self.week_models
            .iter()
            .any(|w| w.used_percentage >= f64::from(week_at))
    }

    /// Issue #3689: the label of the per-model week at or above `week_at`
    /// with the highest use, when every model week at or above it is one of
    /// `named` (`--overflow-ignores-model-week`); `None` when no model week
    /// reaches `week_at` or one that does is not named.
    pub fn ignored_model(&self, week_at: u8, named: ModelSet) -> Option<&str> {
        let spent = |w: &&UsageWindow| w.used_percentage >= f64::from(week_at);
        let models = || self.week_models.iter().filter(spent);
        if models().any(|w| !named.contains(&w.label)) {
            return None;
        }
        models()
            .max_by(|a, b| a.used_percentage.total_cmp(&b.used_percentage))
            .map(|w| w.label.as_str())
    }

    /// Issue #3799: the reading a live login is judged on. When every
    /// per-model week at or above `week_at` is one of `named`, its session
    /// and all-models week alone ([`Self::aggregate_reading`]); else, or
    /// when that would be `Failed`, `reading` as it is.
    pub fn judged_live(&self, reading: Reading, week_at: u8, named: ModelSet) -> Reading {
        if reading == Reading::Failed || self.ignored_model(week_at, named).is_none() {
            return reading;
        }
        match self.aggregate_reading(reading) {
            Reading::Failed => reading,
            judged => judged,
        }
    }

    /// Issue #3799: the labels of the per-model weeks at or above `week_at`
    /// that `named` does not name.
    pub fn due_models(&self, week_at: u8, named: ModelSet) -> Vec<&str> {
        let due = |w: &&UsageWindow| w.used_percentage >= f64::from(week_at);
        let due = self.week_models.iter().filter(due);
        due.filter(|w| !named.contains(&w.label))
            .map(|w| w.label.as_str())
            .collect()
    }

    /// `reading` from the session and the all-models week alone. A model
    /// reaching its limit cannot put a peak in the aggregate window.
    pub fn aggregate_reading(&self, reading: Reading) -> Reading {
        if self.week_models.is_empty() || reading == Reading::Failed {
            return reading;
        }
        let session = self.session.map(|w| w.used);
        let week = self.week.map(|w| w.used);
        if session.is_some_and(|s| s >= 100.0) || week.is_some_and(|w| w >= 100.0) {
            Reading::Exhausted { session, week }
        } else if let Some(week) = week {
            Reading::Measured {
                session: session.unwrap_or(0.0),
                week,
            }
        } else {
            Reading::Failed
        }
    }
}

impl Probed {
    /// Issue #4153: give the decision only the weeks this host uses. Keep
    /// the original windows for storage, step records and the cycle line.
    /// Rebuild from the aggregate even for an exhausted passive reading:
    /// the omitted week may be the only reason it was full.
    pub fn for_models(&self, models: HostModels) -> std::borrow::Cow<'_, Self> {
        let counts = |w: &UsageWindow| models.counts_week(&w.label);
        if self.windows.week_models.iter().all(counts) {
            return std::borrow::Cow::Borrowed(self);
        }
        let mut p = self.clone();
        p.windows.week_models.retain(counts);
        if self.reading != Reading::Failed {
            p.reading = p.with_model_weeks(self.aggregate_reading());
        }
        std::borrow::Cow::Owned(p)
    }

    /// The aggregate reading belongs to the aggregate reset.
    pub fn aggregate_reading(&self) -> Reading {
        self.windows.aggregate_reading(self.reading)
    }

    /// Update the model component and recompute the decision figure. The
    /// session and aggregate windows still belong to the incoming probe.
    pub fn set_model_weeks(&mut self, models: Vec<UsageWindow>) {
        let aggregate = self.aggregate_reading();
        self.windows.week_models = models;
        self.reading = self.with_model_weeks(aggregate);
    }

    pub fn with_model_weeks(&self, aggregate: Reading) -> Reading {
        if self.windows.week_models.is_empty() {
            return aggregate;
        }
        let Some(week) = self.windows.deciding_week().map(|w| w.used) else {
            return aggregate;
        };
        match aggregate {
            Reading::Exhausted { session, week: all } => Reading::Exhausted {
                session,
                week: Some(all.map_or(week, |all| all.max(week))),
            },
            Reading::Measured { .. } | Reading::Failed if self.windows.model_week_reached(100) => {
                Reading::Exhausted {
                    session: self.windows.session.map(|w| w.used),
                    week: Some(week),
                }
            }
            Reading::Measured { session, week: all } => Reading::Measured {
                session,
                week: all.max(week),
            },
            Reading::Failed => Reading::Measured {
                session: self.windows.session.map_or(0.0, |w| w.used),
                week,
            },
        }
    }
}
