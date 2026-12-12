//! Issue #3804: readings that repeat one figure after failed live re-reads,
//! for `step` in `live_fresh.rs`.
//!
//! A failed live re-read (for example on HTTP 429) opens a gap in the
//! series ([`Gap::Open`]). The usage source can then answer, again and
//! again and with new observation times, with one figure while the login
//! goes on working. That figure may be the one it held before the failures,
//! or a higher one first read after them: in the incident the series read
//! 62%, five re-reads failed, the next reading was 72%, and 17 more cycles
//! read 72% while the login ran into its limit.
//!
//! So the first accepted reading after the failures is taken as before: a
//! changed figure is noted, since it carries the rise across the gap, and
//! the gap is then [`Gap::Bridged`]. From then on, while the gap lasts, an
//! accepted reading that repeats the session and all-models week figures of
//! the last accepted reading, in the same session window, is not fresh
//! evidence: the series does not note it, and the decision uses the session
//! use projected to the cycle's clock at the series rate, which counts the
//! first reading after the failures ([`repeat`]). A first reading that
//! already repeats the figures before the failures is such a repeat.
//!
//! The gap ends, and readings are decided as before, once a reading differs
//! from the last accepted one after the first, the series refuses the first
//! one, a reading's session window is a later one, the last point's window
//! can no longer be open, or the series shows no rise (an idle login). A
//! later failed re-read opens it again. Times and percentages only; nothing
//! here is persisted. See "Repeated readings after failed re-reads" in
//! docs/reference/profile-command.md.

use super::series::{Series, Window, window};
use crate::commands::profile::name::ProfileName;

/// Issue #3804: how far the live login has come since a failed live
/// re-read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Gap {
    /// No live re-read has failed since the gap last ended.
    #[default]
    None,
    /// A live re-read failed, and no reading has been taken since.
    Open,
    /// The first reading after the failures has been taken: noted when it
    /// changed the figures, or a repeat. A later reading that differs from
    /// the last accepted one ends the gap.
    Bridged,
}

/// For the accepted reading `figures` (session and all-models week) of live
/// login `name`, in the session window that resets at `resets`, at clock
/// `t`: the session use projected to `t` when the reading is a repeat, which
/// is then not noted. The projection runs from the last point at the series
/// rate over points at least `min_span` apart (`Series::rate`). `None` when
/// the reading is to be noted as before; the caller then reports whether the
/// series added it ([`noted`]). Ends the gap when it no longer holds.
pub(super) fn repeat(
    series: &mut Series,
    name: &ProfileName,
    figures: (f64, f64),
    resets: Option<i64>,
    t: i64,
    min_span: i64,
) -> Option<f64> {
    let gap = series.gap(name);
    if gap == Gap::None {
        return None;
    }
    let last = (series.last_known(name, t)).filter(|l| window(l.resets, resets) != Window::Later);
    let repeats = (series.accepted(name)).is_some_and(|h| (h.session, h.week) == figures);
    let rate = series.rate(min_span).filter(|r| *r > 0.0);
    match (last, repeats, rate) {
        (Some(last), true, Some(rate)) => {
            series.set_gap(name, Gap::Bridged);
            let since = t.saturating_sub(last.at) as f64;
            Some((last.session + rate * since).clamp(0.0, 100.0))
        }
        // The first reading after the failures changes the figures: it
        // carries the rise across the gap, so it is noted and the gap stays.
        (Some(_), false, _) if gap == Gap::Open => None,
        _ => {
            series.set_gap(name, Gap::None);
            None
        }
    }
}

/// After a reading that [`repeat`] left to be noted was offered to the
/// series of `name`, `added` saying whether the series took it: the first
/// reading after the failures bridges the gap, and one the series refused
/// (a lower figure in the same window) ends it.
pub(super) fn noted(series: &mut Series, name: &ProfileName, added: bool) {
    if series.gap(name) == Gap::Open {
        let next = if added { Gap::Bridged } else { Gap::None };
        series.set_gap(name, next);
    }
}
