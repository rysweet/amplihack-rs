//! Issue #4026: the room a login has for the models this host's sessions
//! use (`--models`), as the ranking of swap targets reads it.
//!
//! Issue #4046: one figure decides ([`room`]): what the session, the
//! all-models week and the week of each named model leave, whichever is
//! fullest, since that window stops the work first. So a few points of weekly
//! room never outweigh a session that is nearly spent. A login with no figure
//! for the model ranks beside those with one, on its session and all-models
//! week: that is the most the figure can be, and the login is read for the
//! model before it is taken (`fresh_model.rs`). When that read gives no
//! figure, the login ranks after those with a figure and room, for that
//! cycle. One whose model week is spent ranks last ([`class`]).
//! With no model named, the ranking uses the room now (`target::fit`), and
//! only a spent model week counts beside it, as before (#3689).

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

/// The whole points of room for the named models: 100 less the largest of
/// the session, the all-models week and the week of each named model with a
/// figure. `None` when no model is named.
pub fn room(s: &Settings, m: &Measured) -> Option<u8> {
    if s.models.is_empty() {
        return None;
    }
    let (session, read) = match m.reading {
        Reading::Measured { session, week } => (session, week),
        Reading::Exhausted { .. } | Reading::Failed => (100.0, 100.0),
    };
    let all = m.windows.week.map_or(read, |w: Win| w.used);
    let most = used(s, m).map_or(all, |model| model.max(all)).max(session);
    // Clamped to 0..=100, so the cast is exact.
    Some((100.0 - most).clamp(0.0, 100.0).floor() as u8)
}

impl Measured {
    /// Apply the live projection and the marks the cycle holds for this candidate:
    /// live in another rotator, read for the host's models with no figure (issue
    /// #4026), and confirmed when no other login can be (issue #4103).
    pub fn marked(mut self, extra: &Extra, s: &Settings) -> Self {
        self.model_unread = extra.model_unread.contains(&self.name);
        self.confirmed_first = extra.confirmed_first && extra.confirmed.contains(&self.name);
        self.elsewhere(&extra.live_elsewhere)
            .with_rise(s, extra.session_rise)
    }

    /// Keep a short session eligible, behind those that last.
    pub fn with_rise(mut self, s: &Settings, rise: f64) -> Self {
        self.short_session = rise > 0.0
            && self.with_room(s)
            && matches!(self.reading, Reading::Measured { session, .. }
                if session + rise >= f64::from(s.session_at));
        self
    }
}
