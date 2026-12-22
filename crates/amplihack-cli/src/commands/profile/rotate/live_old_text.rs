//! Issue #3431: a `claude` fallback answer that is older than the readings
//! the rotator holds. The text gives no reading time, so its figures tell:
//! one point or more lower on the session or the all-models week, with no
//! later reset, is old (`usage_older`). The live step then treats the answer
//! as it treats a stale cached figure.

use super::super::super::decide::{Probed, Win};
use super::Point;
use crate::commands::profile::usage_older::{Figure, older_of};

fn figure(w: Option<Win>) -> Option<Figure> {
    w.map(|w| (w.used, w.resets_at))
}

/// Whether `text` is older than the reading `held` of the same login.
pub(in crate::commands::profile::rotate) fn older(held: &Probed, text: &Probed) -> bool {
    let (held, text) = (&held.windows, &text.windows);
    older_of(figure(held.session), figure(text.session))
        || older_of(figure(held.week), figure(text.week))
}

/// Whether the live reading `p`, taken at `t`, is a text answer older than
/// the last accepted point. A figure with no reset time, as an unused window
/// shows, is compared only while the point's own window is open.
pub(super) fn below_last(last: &Point, p: &Probed, t: i64) -> bool {
    if !p.text {
        return false;
    }
    let session = figure(p.windows.session);
    let week = figure(p.windows.week);
    let dated = |f: Option<Figure>| f.is_some_and(|(_, resets)| resets.is_some());
    let all = last.weeks.all;
    (dated(session) || last.open_at(t)) && older_of(Some((last.session, last.resets)), session)
        || (dated(week) || all.is_some_and(|w| w.resets.is_some_and(|r| t < r)))
            && older_of(all.map(|w| (w.used, w.resets)), week)
}
