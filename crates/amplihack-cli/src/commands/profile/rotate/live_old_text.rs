//! Issue #3431: a `claude` fallback answer that is older than the readings
//! the rotator holds. The text gives no reading time, so its figures tell:
//! one point or more lower on the session or the all-models week, with no
//! later reset, is old, unless its session is a point or more higher in the
//! same window or its session window ends later (`usage_older::current`). The
//! live step treats it as a stale cached figure unless the endpoint refused
//! the read with HTTP 429, in which case the refusal stands (issue #4155).

use super::super::super::cycle::{Ctx, event_read::models_belong};
use super::super::super::decide::{Probed, Reading, Win};
use super::super::super::measure::ProbeLabel;
use super::super::super::observe::Snap;
use super::series::Figure as LiveFigure;
use super::{Held, Point, Series};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::usage_older::{Figure, answer_older, current, older_of, repeats};
use amplihack_utils::limit_model::LimitModel;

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
/// and the watch's stored readings. Return true for an old or repeated
/// answer, leaving the refusal for `stored::last_due` in both the walk and
/// the live step. A model week may still meet the threshold.
pub(in crate::commands::profile::rotate) fn resolve(
    ctx: &Ctx,
    snap: &Snap,
    t: i64,
    p: &mut Probed,
    label: &mut Option<ProbeLabel>,
) -> bool {
    if *label != Some(ProbeLabel::Http429)
        || !matches!(p.aggregate_reading(), Reading::Measured { .. })
    {
        return false;
    }
    if let Some(name) = snap.measured_live()
        && let Some(last) = ctx.live_series.last_for(name)
    {
        if below_last(&last, p, t) {
            *p = Probed::failed();
            return true;
        }
        let week = last.weeks.all.map(|w| (w.used, w.resets));
        let held = [Some((last.session, last.resets)), week];
        let read = [figure(p.windows.session), figure(p.windows.week)];
        if last.open_at(t) && repeats(held, read, t) {
            let mut failed = Probed::failed();
            if !p.carried && models_belong(ctx, snap, name, p) {
                failed.windows.model_account = p.windows.model_account;
                failed.windows.week_models = std::mem::take(&mut p.windows.week_models);
                keep_model_weeks(ctx, &last, &mut failed, t);
            }
            *p = failed;
            return true;
        }
    }
    *label = None;
    false
}

/// Keep a model week unless its use dropped in the same open window. An
/// unchanged week can still require a move when a target becomes available.
/// An explicitly selected model still counts when ignored for overflow.
fn keep_model_weeks(ctx: &Ctx, last: &Point, failed: &mut Probed, t: i64) {
    let s = &ctx.settings;
    failed.windows.week_models.retain(|w| {
        let prior = LimitModel::parse(&w.label)
            .and_then(|m| last.figure(LiveFigure::Model(m)))
            .filter(|old| old.resets.is_none_or(|r| r > t));
        s.models.counts_week(&w.label)
            && (!s.models.is_empty() || !s.overflow_ignores_model_week.contains(&w.label))
            && w.resets_at.is_none_or(|r| r > t)
            && prior.is_none_or(|old| w.used_percentage >= old.used)
    });
}

impl Series {
    /// The aggregate figures behind a refused read, for the decision and
    /// its log line. Just after a move only the confirming point exists.
    /// A model week retained by `resolve` can use that point while both
    /// windows are open, without accepting the fallback as a new reading.
    pub(in crate::commands::profile::rotate) fn held_for_probe(
        &self,
        name: &ProfileName,
        t: i64,
        probe: Option<&Probed>,
    ) -> Option<Held> {
        self.held(name, t).or_else(|| {
            let p = probe?;
            if p.reading != Reading::Failed || p.windows.week_models.is_empty() {
                return None;
            }
            let point = self.last_known(name, t)?;
            let week = point.weeks.all.filter(|w| w.resets.is_none_or(|r| t < r))?;
            Some(Held {
                at: point.at,
                session: point.session,
                week: week.used,
                resets: point.resets,
                week_resets: week.resets,
            })
        })
    }
}

/// A week retained by `resolve` that meets the threshold is measured, so
/// the usual model and organisation rules apply even across organisations.
/// Build only the decision's copy with the last good aggregate figures.
/// The probe stays failed for the series, the failure count and storage.
pub(in crate::commands::profile::rotate) fn for_decision(
    ctx: &Ctx,
    plan: Option<&ProfileName>,
    label: Option<ProbeLabel>,
    mut p: Probed,
    t: i64,
) -> Probed {
    let s = &ctx.settings;
    if p.reading == Reading::Failed
        && label == Some(ProbeLabel::Http429)
        && p.windows.model_week_reached(s.week_at)
        && let Some(name) = plan.filter(|n| !s.credit_fallback.is(n))
        && let Some(held) = ctx.live_series.held_for_probe(name, t, Some(&p))
    {
        p.windows.session = Some(Win {
            used: held.session,
            resets_at: held.resets,
        });
        p.windows.week = Some(Win {
            used: held.week,
            resets_at: held.week_resets,
        });
        p.reading = p.with_model_weeks(Reading::Measured {
            session: held.session,
            week: held.week,
        });
        p.unknown = false;
        p.observed_at = Some(held.at);
    }
    p
}
