//! Issue #3431: a `claude` fallback answer that is older than the readings
//! the rotator holds. The text gives no reading time, so its figures tell:
//! one point or more lower on the session or the all-models week, with no
//! later reset, is old, unless its session is a point or more higher in the
//! same window or its session window ends later (`usage_older::current`). The
//! live step treats it as a stale cached figure unless the endpoint refused
//! the read with HTTP 429, in which case the refusal stands (issue #4155).

use super::super::super::cycle::Ctx;
use super::super::super::decide::{Probed, Reading, Win};
use super::super::super::measure::ProbeLabel;
use super::Point;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::usage_older::{Figure, answer_older, current, older_of, repeats};

fn figure(w: Option<Win>) -> Option<Figure> {
    w.map(|w| (w.used, w.resets_at))
}

/// Whether `text`, read at `t`, is older than the reading `held` of the same
/// login.
pub(in crate::commands::profile::rotate) fn older(held: &Probed, text: &Probed, t: i64) -> bool {
    let figures = |p: &Probed| [figure(p.windows.session), figure(p.windows.week)];
    answer_older(figures(held), figures(text), t)
}

/// Whether the live reading `p`, taken at `t`, is a text answer older than
/// the last accepted point. A figure with no reset time, as an unused window
/// shows, is compared only while the point's own window is open.
pub(super) fn below_last(last: &Point, p: &Probed, t: i64) -> bool {
    let session = figure(p.windows.session);
    let week = figure(p.windows.week);
    let held = Some((last.session, last.resets));
    if !p.text || current(held, session, t) {
        return false;
    }
    let dated = |f: Option<Figure>| f.is_some_and(|(_, resets)| resets.is_some());
    let all = last.weeks.all;
    (dated(session) || last.open_at(t)) && older_of(held, session)
        || (dated(week) || all.is_some_and(|w| w.resets.is_some_and(|r| t < r)))
            && older_of(all.map(|w| (w.used, w.resets)), week)
}

/// Issue #4155: resolve the provisional 429 before the walk, the decision
/// and the watch's stored readings. A new figure clears the label. An old
/// answer or a repeat leaves exactly the failed probe the endpoint gave,
/// so the walk and the live step both use `stored::last_due`. Returns
/// true when an answer was replaced with a refusal.
pub(in crate::commands::profile::rotate) fn resolve(
    ctx: &Ctx,
    name: Option<&ProfileName>,
    t: i64,
    p: &mut Probed,
    label: &mut Option<ProbeLabel>,
) -> bool {
    if *label != Some(ProbeLabel::Http429) || !matches!(p.reading, Reading::Measured { .. }) {
        return false;
    }
    let last = name.and_then(|n| ctx.live_series.last_for(n));
    let stale = last.is_some_and(|last| {
        let week = last.weeks.all.map(|w| (w.used, w.resets));
        let held = [Some((last.session, last.resets)), week];
        let read = [figure(p.windows.session), figure(p.windows.week)];
        below_last(&last, p, t) || last.open_at(t) && repeats(held, read, t)
    });
    if stale {
        *p = Probed::failed();
    } else {
        *label = None;
    }
    stale
}
