//! Issue #3431: whether a usage answer is older than one already held. The
//! `/usage` text can show figures from before the last reading, with no time
//! of its own, so a lower figure in the same window is taken as the older
//! one. A fall is possible: an owner can reset a login's allowance in the
//! middle of its week, and the week keeps its end. A direct reading settles
//! which it is. Pure functions of their arguments.

use super::usage_parse::{UsageReport, UsageWindow};

/// Reset times at most this far apart name the same window: the text prints
/// the reset to the minute or the hour, other sources give the second.
pub const SAME_WINDOW_SECS: i64 = 3600;

/// How far a figure has to be below another to be lower: the text gives
/// whole points.
const LOWER_BY: f64 = 1.0;

/// One window's use, and when it resets if that is known.
pub type Figure = (f64, Option<i64>);

/// Whether `new` is lower than `last` with no later reset, so that no new
/// window explains the difference.
fn lower(last: Figure, new: Figure) -> bool {
    let later = (last.1.zip(new.1)).is_some_and(|(l, n)| n > l.saturating_add(SAME_WINDOW_SECS));
    !later && last.0 - new.0 >= LOWER_BY
}

/// Whether `new` is older than `last`: [`lower`], or from an earlier window.
pub fn older(last: Figure, new: Figure) -> bool {
    let earlier = (last.1.zip(new.1)).is_some_and(|(l, n)| n < l.saturating_sub(SAME_WINDOW_SECS));
    earlier || lower(last, new)
}

/// [`older`] for windows either side may not have shown.
pub fn older_of(last: Option<Figure>, new: Option<Figure>) -> bool {
    last.zip(new).is_some_and(|(last, new)| older(last, new))
}

/// Whether the text answer `text` is older than the reading `held`, by its
/// session or its all-models week.
pub fn report_older(held: &UsageReport, text: &UsageReport) -> bool {
    let fig = |w: &Option<UsageWindow>| w.as_ref().map(|w| (w.used_percentage, w.resets_at));
    older_of(fig(&held.session), fig(&text.session))
        || older_of(fig(&held.week_all), fig(&text.week_all))
}
