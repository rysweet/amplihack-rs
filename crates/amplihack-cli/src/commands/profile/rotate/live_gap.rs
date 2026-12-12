//! Issue #3804: readings that repeat one figure after failed live re-reads,
//! for `step` in `live_fresh.rs`.
//!
//! A failed live re-read (for example on HTTP 429) marks a gap in the
//! series (`Series::set_gap`). The usage source can then answer, again and
//! again and with new observation times, with the figure it held before the
//! gap while the login goes on working. So while the gap is marked, an
//! accepted reading that repeats the session and all-models week figures of
//! the last accepted reading, in the same session window, is not fresh
//! evidence: the series does not note it, and the decision uses the session
//! use projected to the cycle's clock from the rise before the gap
//! ([`projected`]). The cycle swaps when that projection reaches
//! `--session-at`.
//!
//! The gap ends, and readings are decided as before, once a figure changes,
//! the reading's session window is a later one, the last point's window can
//! no longer be open, or the series did not rise before the gap (an idle
//! login). Times and percentages only; nothing here is persisted. See
//! "Repeated readings after failed re-reads" in
//! docs/reference/profile-command.md.

use super::series::{Series, Window, window};
use crate::commands::profile::name::ProfileName;

/// The session use of live login `name` projected to the clock `t` from the
/// rise before the gap, when the accepted reading `figures` (session and
/// all-models week), in the session window that resets at `resets`,
/// repeats the last accepted reading after a failed re-read. The rise is the
/// series rate over points at least `min_span` apart (`Series::rate`), from
/// the last point. `None` when no gap is marked; otherwise `None` ends it.
pub(super) fn projected(
    series: &mut Series,
    name: &ProfileName,
    figures: (f64, f64),
    resets: Option<i64>,
    t: i64,
    min_span: i64,
) -> Option<f64> {
    if !series.in_gap(name) {
        return None;
    }
    let repeats = (series.accepted(name)).is_some_and(|h| (h.session, h.week) == figures);
    let rise = (series.last_known(name, t))
        .filter(|last| repeats && window(last.resets, resets) != Window::Later)
        .zip(series.rate(min_span).filter(|r| *r > 0.0));
    let Some((last, rate)) = rise else {
        series.set_gap(name, false);
        return None;
    };
    let gap = t.saturating_sub(last.at) as f64;
    Some((last.session + rate * gap).clamp(0.0, 100.0))
}
