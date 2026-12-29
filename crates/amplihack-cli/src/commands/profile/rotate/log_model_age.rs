//! Issue #4026: model weeks and their ages on the cycle line.

use super::super::super::decide::{Probed, Reading};
use super::super::super::measure::ProbeLabel;
use super::super::super::settings::HostModels;
use super::Shown;

/// How old the deciding model's figure of `p` was at `now`, in whole
/// seconds, when it was read before the cycle began measuring at
/// `measured_at`; `None` when the cycle read it, when no model decides the
/// week, or when the figure has no time.
pub(super) fn model_age(p: &Probed, shown: &Shown, measured_at: i64, now: i64) -> Option<u64> {
    let model = shown.week_model.as_deref()?;
    let week = p.windows.week_models.iter().find(|w| w.label == model)?;
    let at = week.observed_at.filter(|at| *at < measured_at)?;
    Some(u64::try_from(now.saturating_sub(at)).unwrap_or(0))
}

impl Shown {
    /// #4160: the last good figures keep their own age. Show the model
    /// week retained from this cycle's fallback beside them.
    pub(super) fn show_fallback_week(&mut self, label: ProbeLabel, live: Option<&Probed>) {
        if label == ProbeLabel::Http429
            && let Some(p) = live.filter(|p| p.reading == Reading::Failed)
            && let Some(week) = p.windows.deciding_week()
            && let Some(model) = week.model
        {
            self.note = Some(format!("fallback w={}%({model})", super::pct(week.used)));
        }
    }

    /// Keep the deciding percentage first. Show the other observed weeks
    /// separately so they cannot supply its origin or cache age (#4153).
    pub(super) fn for_models(p: &Probed, models: HostModels) -> Self {
        let mut shown = Self::of(&p.for_models(models));
        shown.not_counted = p
            .windows
            .week_models
            .iter()
            .filter(|w| !models.counts_week(&w.label))
            .map(|w| {
                format!(
                    ",not-counted={}%({})",
                    super::pct(w.used_percentage),
                    w.label
                )
            })
            .collect();
        shown
    }

    /// `<sep>model-cached=<n>s` for a model figure the cycle did not read,
    /// else nothing.
    pub(super) fn model_age(&self, sep: &str) -> String {
        self.model_cached
            .map_or_else(String::new, |n| format!("{sep}model-cached={n}s"))
    }
}
