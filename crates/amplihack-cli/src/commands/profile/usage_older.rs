//! Issue #3431: whether a usage answer is older than one already held. The
//! `/usage` text can show figures from before the last reading, with no time
//! of its own, so a lower figure in the same window is taken as the older
//! one. A fall is possible: an owner can reset a login's allowance in the
//! middle of its week, and the week keeps its end. A direct reading settles
//! which it is. Issue #4035: and how far a model's week can have risen since
//! it was read, from the rise of the all-models week. Pure functions of
//! their arguments.

use super::usage_parse::{UsageReport, UsageWindow};

/// Reset times at most this far apart name the same window: the text prints
/// the reset to the minute or the hour, other sources give the second.
pub const SAME_WINDOW_SECS: i64 = 3600;

/// How far a figure has to be below another to be lower: the text gives
/// whole points.
const LOWER_BY: f64 = 1.0;

/// Issue #4035: the points a model's week rises, at most, for each point of
/// the all-models week. The most measured on real logins was below 1.8.
const RISE: f64 = 2.0;

/// Issue #4035: the points of the all-models week after which a model's week
/// is read again whatever it was, to check it and [`RISE`].
const READ_AGAIN: f64 = 5.0;

/// One window's use, and when it resets if that is known.
pub type Figure = (f64, Option<i64>);

/// Issue #4035: the whole points the all-models week `now` is above `then`,
/// where it was when a model's week was last read. `None` when it is lower,
/// in another window, or a reset is not known.
fn moved(then: Figure, now: Figure) -> Option<f64> {
    let (a, b) = then.1.zip(now.1)?;
    let rise = now.0 - then.0;
    ((a - b).abs() <= SAME_WINDOW_SECS && rise >= 0.0).then(|| rise.floor())
}

/// Issue #4035: a model's week read at `kept` per cent, with the most it can
/// have risen since: [`RISE`] for each point the all-models week has moved,
/// and for the part of a point that whole figures do not show. A move that
/// cannot be told counts as none.
pub fn risen(kept: f64, then: Option<Figure>, now: Option<Figure>) -> f64 {
    let points = then.zip(now).and_then(|(then, now)| moved(then, now));
    kept + RISE * (points.unwrap_or(0.0) + 1.0)
}

/// Issue #4035: whether a model's week read at `kept` per cent has to be read
/// again: the all-models week has moved [`READ_AGAIN`] points, is lower or is
/// in another window, or the kept week can have reached ([`risen`]) the next
/// figure that changes a decision. That is `week_at`, where the login is due
/// to be left, and from there 100, where any login with room is better.
pub fn read_again(kept: f64, then: Option<Figure>, now: Option<Figure>, week_at: f64) -> bool {
    let points = then.zip(now).and_then(|(then, now)| moved(then, now));
    let next = if kept < week_at { week_at } else { 100.0 };
    points.is_none_or(|p| p >= READ_AGAIN) || (kept < next && risen(kept, then, now) >= next)
}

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
