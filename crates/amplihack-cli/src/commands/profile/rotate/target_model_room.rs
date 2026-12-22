//! Issue #4026: the room a login has for the models this host's sessions
//! use (`--models`), as the ranking of swap targets reads it.
//!
//! The smaller of the room for the model and the all-models room decides. A
//! login with no figure for the model ranks beside those with one, on its
//! all-models room: that is the most the smaller of the two can be, and the
//! login is read for the model before it is taken (`fresh_model.rs`). When
//! that read gives no figure, the login ranks after those with a figure and
//! room, for that cycle. One whose model week is spent ranks last. Where
//! several models are named, the room for the model is the smallest over
//! those with a figure.
//! With no model named, only a spent model week counts, as before (#3689).

use super::super::super::settings::{HostModels, Settings};
use super::super::{Measured, Reading, Win};
use crate::commands::profile::rotate::decide::target_seen::Extra;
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
/// the named models or not read for them yet, 1 when this cycle's read for
/// them gave no figure and none is held, 2 with a model week spent.
pub fn class(s: &Settings, m: &Measured) -> u8 {
    if m.windows.model_week_reached(s.week_at) {
        2
    } else {
        u8::from(m.model_unread && used(s, m).is_none())
    }
}

/// The whole points of weekly room for the named models: the smaller of
/// the model's room and the all-models room, or the all-models room with no
/// figure for them. `None` when no model is named.
pub fn weekly(s: &Settings, m: &Measured) -> Option<u8> {
    if s.models.is_empty() {
        return None;
    }
    let read = match m.reading {
        Reading::Measured { week, .. } => week,
        Reading::Exhausted { .. } | Reading::Failed => 100.0,
    };
    let all = m.windows.week.map_or(read, |w: Win| w.used);
    // Clamped to 0..=100, so the cast is exact.
    let most = used(s, m).map_or(all, |model| model.max(all));
    Some((100.0 - most).clamp(0.0, 100.0).floor() as u8)
}

impl Measured {
    /// The marks the cycle's `extra` holds for this candidate: live in
    /// another rotator, and read for the host's models with no figure
    /// (issue #4026).
    pub fn marked(mut self, extra: &Extra) -> Self {
        self.model_unread = extra.model_unread.contains(&self.name);
        self.elsewhere(&extra.live_elsewhere)
    }
}
