//! Issue #3431: whether a usage answer is older than one already held. The
//! `/usage` text can show figures from before the last reading, with no time
//! of its own, so a lower figure in the same window is taken as the older
//! one. A fall is possible: an owner can reset a login's allowance in the
//! middle of its week, and the week keeps its end. A direct reading settles
//! which it is, and so does the session (issue #4031): an old answer cannot
//! show a higher session than the last reading in its session window, nor a
//! later session window. An answer that shows either is current ([`current`]),
//! and its lower week is a reset. Issue #4035: and how far a model's week can
//! have risen since it was read, from the rise of the all-models week, and
//! whether it can stand beside an all-models week ([`beyond`]). Pure functions
//! of their arguments.

use super::usage_parse::{UsageReport, UsageWindow};

/// Reset times at most this far apart name the same window: the text prints
/// the reset to the minute or the hour, other sources give the second.
pub const SAME_WINDOW_SECS: i64 = 3600;

/// The length of a session window. A figure read at `at` belongs to a
/// window that has ended by `at + SESSION_WINDOW_SECS` at the latest.
pub const SESSION_WINDOW_SECS: i64 = 5 * 3600;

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

/// Issue #4125: whether a model's week `used` is more than it can have reached
/// ([`RISE`]) from 0 to the all-models week `all` of the same window. It was
/// then read before a reset, and `all` after it.
pub fn beyond(used: Figure, all: Figure) -> bool {
    moved((0.0, used.1), all).is_some_and(|points| used.0 > RISE * (points + 1.0))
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

/// Issue #4031: whether `a` is a point or more above `b` in the same window.
/// Both resets have to be known.
pub fn above(a: Option<Figure>, b: Option<Figure>) -> bool {
    a.zip(b).is_some_and(|((a, a_resets), (b, b_resets))| {
        let apart = a_resets.zip(b_resets).map(|(a, b)| a.abs_diff(b));
        apart.is_some_and(|d| d <= SAME_WINDOW_SECS.unsigned_abs()) && a - b >= LOWER_BY
    })
}

/// Issue #4031: whether an answer read at `now` with the session `new` cannot
/// be older than a reading with the session `last`: its session is [`above`]
/// the last one, or its session window ends later. The text gives the end as a
/// time of day, so the end of a window that is over is read as the next day's.
/// An end further ahead than a session window is long is therefore no later
/// window.
pub fn current(last: Option<Figure>, new: Option<Figure>, now: i64) -> bool {
    let end = |f: Option<Figure>| f.and_then(|(_, resets)| resets);
    let latest = now.saturating_add(SESSION_WINDOW_SECS + SAME_WINDOW_SECS);
    let later = |(l, n): (i64, i64)| n > l.saturating_add(SAME_WINDOW_SECS) && n <= latest;
    above(new, last) || end(last).zip(end(new)).is_some_and(later)
}

/// Whether an answer read at `now` with the session and all-models week `new`
/// is older than the reading `last` of the same login: older on either, unless
/// its session shows it is [`current`]. A window of `last` that has ended says
/// nothing about a figure that gives no reset time.
pub fn answer_older(last: [Option<Figure>; 2], new: [Option<Figure>; 2], now: i64) -> bool {
    let dated = |f: Option<Figure>| f.is_some_and(|(_, resets)| resets.is_some());
    let open = |f: Option<Figure>| f.is_some_and(|(_, resets)| resets.is_none_or(|r| now < r));
    let older = |i: usize| (dated(new[i]) || open(last[i])) && older_of(last[i], new[i]);
    !current(last[0], new[0], now) && (older(0) || older(1))
}

/// Issue #4155: a fallback repeating both figures after HTTP 429 does
/// not renew them. Text gives whole points, so a difference smaller than
/// one point in either direction can be the same reading. A later window
/// is new evidence. A login with no session window has zero session use.
pub fn repeats(last: [Option<Figure>; 2], new: [Option<Figure>; 2], now: i64) -> bool {
    let session = |s: Option<Figure>| s.map_or(0.0, |s| s.0);
    let Some(((week, end), (used, reset))) = last[1].zip(new[1]) else {
        return false;
    };
    (session(last[0]) - session(new[0])).abs() < LOWER_BY
        && (week - used).abs() < LOWER_BY
        && !current(last[0], new[0], now)
        && end
            .zip(reset)
            .is_none_or(|(a, b)| b <= a.saturating_add(SAME_WINDOW_SECS))
}

/// Whether the text answer `text`, read at `now`, is older than the reading
/// `held`, by its session or its all-models week.
pub fn report_older(held: &UsageReport, text: &UsageReport, now: i64) -> bool {
    let fig = |w: &Option<UsageWindow>| w.as_ref().map(|w| (w.used_percentage, w.resets_at));
    let figures = |r: &UsageReport| [fig(&r.session), fig(&r.week_all)];
    answer_older(figures(held), figures(text), now)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: i64 = 3600;

    /// Without reset times `current` cannot tell that the session rose.
    /// A whole point in either figure still distinguishes the answers.
    #[test]
    fn a_repeat_can_lose_a_fraction_but_not_a_whole_point() {
        let figures = |s, w| [Some((s, None)), Some((w, None))];
        let held = figures(78.4, 20.4);
        assert!(repeats(held, figures(78.0, 20.0), 0));
        assert!(repeats(held, figures(79.0, 21.0), 0));
        let whole = figures(78.0, 20.0);
        assert!(!repeats(whole, figures(79.0, 20.0), 0));
        assert!(!repeats(whole, figures(78.0, 21.0), 0));
    }

    /// Issue #4031: the text gives a session's end as a time of day, so the
    /// end of a window that is over is read as the next day's.
    #[test]
    fn a_later_session_window_shows_a_current_answer_and_the_next_day_does_not() {
        let now = 1_900_000_000;
        let (ended, week) = (now - HOUR, Some(now + 60 * HOUR));
        let held = [Some((30.0, Some(ended))), Some((80.0, week))];
        let read = |ends: i64| [Some((10.0, Some(ends))), Some((20.0, week))];
        assert!(!answer_older(held, read(now + 4 * HOUR), now));
        assert!(answer_older(held, read(ended + 24 * HOUR), now));
    }
}
