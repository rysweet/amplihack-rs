//! Issue #4026: the age of a model's week on the cycle line.

use super::super::super::decide::Probed;
use super::Shown;

/// How old the deciding model's figure of `p` was at `now`, in whole
/// seconds, when it was read before the cycle began measuring at
/// `measured_at`; `None` when the cycle read it, when no model decides the
/// week, or when the figure has no time.
pub(super) fn model_age(p: &Probed, measured_at: i64, now: i64) -> Option<u64> {
    let model = p.windows.deciding_week()?.model?;
    let week = p.windows.week_models.iter().find(|w| w.label == model)?;
    let at = week.observed_at.filter(|at| *at < measured_at)?;
    Some(u64::try_from(now.saturating_sub(at)).unwrap_or(0))
}

impl Shown {
    /// `<sep>model-cached=<n>s` for a model figure the cycle did not read,
    /// else nothing.
    pub(super) fn model_age(&self, sep: &str) -> String {
        self.model_cached
            .map_or_else(String::new, |n| format!("{sep}model-cached={n}s"))
    }
}
