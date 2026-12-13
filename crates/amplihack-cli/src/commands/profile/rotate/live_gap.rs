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
//! So the first accepted reading after the failures is taken as before, and
//! the gap is then [`Gap::Bridged`] from it: from the reading itself when it
//! changed the figures, since it carries the rise across the gap, or from
//! the last point before the failures when it repeats that point's figures.
//! From then on, while the gap lasts, an accepted reading that repeats the
//! session and all-models week figures of the last accepted reading, in the
//! same session window, is not fresh evidence ([`repeat`]). It is still
//! noted and held exactly as without this rule, so the series, its
//! one-interval projection and every later re-read are the ones the cycle
//! has without it. The decision takes the larger of that projection and the
//! session use projected from the bridging point to the cycle's clock, so a
//! repeat is never decided below what the series alone gives.
//!
//! The projection to the clock runs at the larger of two rates, fixed when
//! the gap is bridged. The rise across the gap ([`across`]) runs from the
//! last point before the failures to the first point after them, over
//! whatever span lies between them. It has no floor of one `--interval`:
//! the failed re-reads lie in that span, and at the default 600 s such a
//! floor would leave the logged rise, ten points in seven minutes, with no
//! rate. A short span gives a steeper rate, which swaps sooner, never later.
//! The series rate (`Series::rate`, over points at least one interval
//! apart), as it stands when the gap is bridged, covers a rise before the
//! failures; repeats noted later do not lower it.
//!
//! The gap ends, and readings are decided as before, once a reading differs
//! from the last accepted one after the first, the series refuses the first
//! one, a reading's session window is a later one than the bridging
//! point's, that point's window can no longer be open, or neither rate
//! shows a rise (an idle login). A failed re-read while repeats are held
//! opens it again from the same bridging point and rate.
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
    /// is the last point before the failures, or the bridging point of an
    /// earlier gap whose repeats were being held; `rate` that gap's rate, in
    /// points per second.
    Open {
        before: Option<Point>,
        rate: Option<f64>,
    },
    /// The first reading after the failures has been taken. `from` is the
    /// point the projection to the clock runs from, and `rate` its rate in
    /// points per second, both fixed here. A later reading that differs from
    /// the last accepted one ends the gap.
    Bridged { from: Point, rate: Option<f64> },
}

/// Opens the gap of live login `name` after a failed live re-read. The
/// first failure records the last point before it, and later ones keep it.
/// A failure while repeats are held keeps the bridging point and its rate.
pub(super) fn open(series: &mut Series, name: &ProfileName) {
    let next = match series.gap(name) {
        open @ Gap::Open { .. } => open,
        Gap::Bridged { from, rate } => Gap::Open {
            before: Some(from),
            rate,
        },
        Gap::None => Gap::Open {
            before: series.last_for(name),
            rate: None,
        },
    };
    series.set_gap(name, next);
}

/// For the accepted reading `figures` (session and all-models week) of live
/// login `name`, in the session window that resets at `resets`, at clock
/// `t`, called before the series is offered the reading: the session use
/// projected to `t` when the reading is a repeat. The projection runs from
/// the bridging point at the gap's rate; a first reading that repeats the
/// last point before the failures bridges the gap there, at the larger of
/// any earlier gap's rate and the series rate over points at least
/// `min_span` apart (`Series::rate`). `None` when the reading is no repeat;
/// the caller then reports whether the series added it ([`noted`]). Ends the
/// gap when it no longer holds. The reading is noted either way.
pub(super) fn repeat(
    series: &mut Series,
    name: &ProfileName,
    figures: (f64, f64),
    resets: Option<i64>,
    t: i64,
    min_span: i64,
) -> Option<f64> {
    let gap = series.gap(name);
    let (from, rate) = match gap {
        Gap::None => return None,
        Gap::Open { before, rate } => (before, larger(rate, series.rate(min_span))),
        Gap::Bridged { from, rate } => (Some(from), rate),
    };
    let from = from.filter(|p| p.open_at(t) && window(p.resets, resets) != Window::Later);
    let repeats = (series.accepted(name)).is_some_and(|h| (h.session, h.week) == figures);
    match (from, repeats, rate.filter(|r| *r > 0.0)) {
        (Some(from), true, Some(r)) => {
            series.set_gap(name, Gap::Bridged { from, rate });
            let since = t.saturating_sub(from.at) as f64;
            Some((from.session + r * since).clamp(0.0, 100.0))
        }
        // The first reading after the failures changes the figures: it
        // carries the rise across the gap, so the gap stays open until the
        // series has taken it.
        (Some(_), false, _) if matches!(gap, Gap::Open { .. }) => None,
        _ => {
            series.set_gap(name, Gap::None);
            None
        }
    }
}

/// After the reading was offered to the series of `name`, `added` saying
/// whether the series took it. While the gap is open (the first reading
/// after the failures changed the figures), one taken bridges the gap from
/// it, at the larger of the rise across the gap and the series rate over
/// points at least `min_span` apart; one refused (a lower figure in the same
/// window) ends it. Otherwise nothing changes.
pub(super) fn noted(series: &mut Series, name: &ProfileName, added: bool, min_span: i64) {
    if let Gap::Open { before, .. } = series.gap(name) {
        let next = match series.last_for(name).filter(|_| added) {
            Some(from) => Gap::Bridged {
                from,
                rate: larger(across(before, from), series.rate(min_span)),
            },
            None => Gap::None,
        };
        series.set_gap(name, next);
    }
}

/// The larger of two rates, either of which may be missing.
fn larger(a: Option<f64>, b: Option<f64>) -> Option<f64> {
    a.into_iter().chain(b).reduce(f64::max)
}

/// The rise across a gap, in session points per second: from `before`, the
/// last point before the failed re-reads, to `after`, the first accepted
/// after them, over whatever span lies between them. `None` unless the
/// later point was read later, in the same session window, and its session
/// figure is higher.
fn across(before: Option<Point>, after: Point) -> Option<f64> {
    let before = before?;
    let span = after.at.checked_sub(before.at).filter(|s| *s > 0)?;
    let rise = after.session - before.session;
    let same = window(before.resets, after.resets) != Window::Later;
    Some(rise / span as f64).filter(|r| same && r.is_finite() && *r > 0.0)
}
