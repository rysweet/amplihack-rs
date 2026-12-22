//! Issue #4026: the room a login has for the models this host's sessions
//! use (`--models`), as the ranking of swap targets reads it.
//!
//! A login with a figure for a named model and no model's week at
//! `--week-at` ranks before one with no such figure, and one whose model
//! week is spent ranks last. Among the first, the smaller of the room for
//! the model and the all-models room decides. Where several models are
//! named, the room for the model is the smallest over those with a figure.
//! With no model named, only a spent model week counts, as before (#3689).

use super::super::super::settings::{HostModels, Settings};
use super::super::{Measured, Reading, Win};
use crate::commands::profile::usage_parse::UsageWindow;
use amplihack_utils::limit_model::LimitModel;

/// Whether `w` is the week of a model in `models`.
pub fn named(models: HostModels, w: &UsageWindow) -> bool {
    LimitModel::parse(&w.label).is_some_and(|m| models.contains(m))
}

/// The use of the fullest named model's week; `None` with no figure.
fn used(s: &Settings, m: &Measured) -> Option<f64> {
    let weeks = m.windows.week_models.iter().filter(|w| named(s.models, w));
    weeks.map(|w| w.used_percentage).reduce(f64::max)
}

/// The first step of the ranking on models, lower first: 0 with room for
/// the named models, 1 with no figure for them, 2 with a model week spent.
pub fn class(s: &Settings, m: &Measured) -> u8 {
    if m.windows.model_week_reached(s.week_at) {
        2
    } else {
        u8::from(!s.models.is_empty() && used(s, m).is_none())
    }
}

/// The whole points of weekly room for the named models: the smaller of
/// the model's room and the all-models room. `None` with no such figure.
pub fn weekly(s: &Settings, m: &Measured) -> Option<u8> {
    let model = used(s, m)?;
    let read = match m.reading {
        Reading::Measured { week, .. } => week,
        Reading::Exhausted { .. } | Reading::Failed => 100.0,
    };
    let all = m.windows.week.map_or(read, |w: Win| w.used);
    // Clamped to 0..=100, so the cast is exact.
    Some((100.0 - model.max(all)).clamp(0.0, 100.0).floor() as u8)
}
