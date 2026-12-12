//! Issue #3804: readings that repeat one figure after failed live re-reads,
//! for `step` in `live_fresh.rs`.
//!
//! A failed live re-read (for example on HTTP 429) opens a gap in the
//! series ([`open`]). The usage source can then answer, again and again and
//! with new observation times, with one figure while the login goes on
//! working. That figure may be the one it held before the failures, or a
//! higher one first read after them: in the incident the series read 62%,
//! five re-reads failed, the next reading was 72%, and 17 more cycles read
//! 72% while the login ran into its limit.
//!
//! So the first accepted reading after the failures is taken as before: a
//! changed figure is noted, since it carries the rise across the gap, and
//! the gap is then [`Gap::Bridged`]. From then on, while the gap lasts, an
//! accepted reading that repeats the session and all-models week figures of
//! the last accepted reading, in the same session window, is not fresh
//! evidence: the series does not note it, and the decision uses the session
//! use projected to the cycle's clock ([`repeat`]). A first reading that
//! already repeats the figures before the failures is such a repeat.
//!
//! The projection runs from the last point at the larger of two rates. The
//! rise across the gap ([`across`]) runs from the last point before the
//! failures to the first point after them, over whatever span lies between
//! them. It has no floor of one `--interval`: the failed re-reads lie in
//! that span, and at the default 600 s such a floor would leave the logged
//! rise, ten points in seven minutes, with no rate. A short span gives a
//! steeper rate, which swaps sooner, never later. The series rate
//! (`Series::rate`, over points at least one interval apart) covers a rise
//! before the failures.
//!
//! The gap ends, and readings are decided as before, once a reading differs
//! from the last accepted one after the first, the series refuses the first
//! one, a reading's session window is a later one, the last point's window
//! can no longer be open, or neither rate shows a rise (an idle login). A
//! failed re-read while repeats are held opens it again and keeps the rise
//! across the gap, since the repeats were not accepted readings.
//!
//! A login that rose and then really stops is projected all the same, and
//! swapped with `reason=projected` once the projection reaches
//! `--session-at`: its repeats cannot be told from a stale reading. Times
//! and percentages only; nothing here is persisted. See "Repeated readings
//! after failed re-reads" in docs/reference/profile-command.md.

use super::series::{Point, Series, Window, window};
use crate::commands::profile::name::ProfileName;

/// Issue #3804: how far the live login has come since a failed live
/// re-read.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) enum Gap {
    /// No live re-read has failed since the gap last ended.
    #[default]
    None,
    /// A live re-read failed, and no reading has been taken since. `before`
    /// is the last point before the failures; `rise` the rise across an
    /// earlier gap whose repeats were being held, in points per second.
    Open {
        before: Option<Point>,
        rise: Option<f64>,
    },
    /// The first reading after the failures has been taken: noted when it
    /// changed the figures, or a repeat. `rise` is the rise across the gap,
    /// in points per second ([`across`]). A later reading that differs from
    /// the last accepted one ends the gap.
    Bridged { rise: Option<f64> },
}

/// Opens the gap of live login `name` after a failed live re-read. The
/// first failure records the last point before it, and later ones keep it.
/// A failure while repeats are held records the last point again and keeps
/// the rise across the gap.
pub(super) fn open(series: &mut Series, name: &ProfileName) {
    let next = match series.gap(name) {
        open @ Gap::Open { .. } => open,
        Gap::Bridged { rise } => Gap::Open {
            before: series.last_for(name),
            rise,
        },
        Gap::None => Gap::Open {
            before: series.last_for(name),
            rise: None,
        },
    };
    series.set_gap(name, next);
}

/// For the accepted reading `figures` (session and all-models week) of live
/// login `name`, in the session window that resets at `resets`, at clock
/// `t`: the session use projected to `t` when the reading is a repeat, which
/// is then not noted. The projection runs from the last point at the larger
/// of the rise across the gap and the series rate over points at least
/// `min_span` apart (`Series::rate`). `None` when the reading is to be noted
/// as before; the caller then reports whether the series added it
/// ([`noted`]). Ends the gap when it no longer holds.
pub(super) fn repeat(
    series: &mut Series,
    name: &ProfileName,
    figures: (f64, f64),
    resets: Option<i64>,
    t: i64,
    min_span: i64,
) -> Option<f64> {
    let gap = series.gap(name);
    let rise = match gap {
        Gap::None => return None,
        Gap::Open { rise, .. } | Gap::Bridged { rise } => rise,
    };
    let last = (series.last_known(name, t)).filter(|l| window(l.resets, resets) != Window::Later);
    let repeats = (series.accepted(name)).is_some_and(|h| (h.session, h.week) == figures);
    let rate = (rise.into_iter().chain(series.rate(min_span)))
        .reduce(f64::max)
        .filter(|r| *r > 0.0);
    match (last, repeats, rate) {
        (Some(last), true, Some(rate)) => {
            series.set_gap(name, Gap::Bridged { rise });
            let since = t.saturating_sub(last.at) as f64;
            Some((last.session + rate * since).clamp(0.0, 100.0))
        }
        // The first reading after the failures changes the figures: it
        // carries the rise across the gap, so it is noted and the gap stays.
        (Some(_), false, _) if matches!(gap, Gap::Open { .. }) => None,
        _ => {
            series.set_gap(name, Gap::None);
            None
        }
    }
}

/// After a reading that [`repeat`] left to be noted was offered to the
/// series of `name`, `added` saying whether the series took it: the first
/// reading after the failures bridges the gap with the rise across it, and
/// one the series refused (a lower figure in the same window) ends it.
pub(super) fn noted(series: &mut Series, name: &ProfileName, added: bool) {
    if let Gap::Open { before, .. } = series.gap(name) {
        let next = if added {
            Gap::Bridged {
                rise: across(before, series.last_for(name)),
            }
        } else {
            Gap::None
        };
        series.set_gap(name, next);
    }
}

/// The rise across a gap, in session points per second: from `before`, the
/// last point before the failed re-reads, to `after`, the first accepted
/// after them, over whatever span lies between them. `None` unless the
/// later point was read later, in the same session window, and its session
/// figure is higher.
fn across(before: Option<Point>, after: Option<Point>) -> Option<f64> {
    let (before, after) = (before?, after?);
    let span = after.at.checked_sub(before.at).filter(|s| *s > 0)?;
    let rise = after.session - before.session;
    let same = window(before.resets, after.resets) != Window::Later;
    Some(rise / span as f64).filter(|r| same && r.is_finite() && *r > 0.0)
}
