//! Issue #3962: the rate and the look-ahead of the live projection, both
//! read from the [`Series`]. Pure state and functions of their arguments:
//! no file, process or clock. See "Projected swap" in
//! docs/reference/profile-command.md.

use super::super::super::super::decide::{Measured, Probed, Reading, Windows};
use super::super::super::super::fresh::{made_read, read_at};
use super::super::super::super::observe::{Probes, model_evidence};
use super::super::super::super::settings::{Settings, live_no_room};
use super::super::projected;
use super::{Point, SAME_WINDOW_SECS, Series, contradicts};
use crate::commands::profile::name::ProfileName;
use amplihack_utils::limit_model::LimitModel;

impl Series {
    /// Session points per second: the larger of the rate from the first
    /// point to the last and, issue #3962, the rate between the two newest
    /// points, each over points at least `min_span` seconds apart (and at
    /// least one second). A rise that speeds up shows between the newest
    /// points first; the whole series dilutes it with the slow start.
    ///
    /// The rotator passes `--interval`. Two readings a few seconds apart, a
    /// direct read and a status line written just after it, say little
    /// about the rate, and a one-point rise over five seconds would project
    /// 24 points ahead over a 120-second interval. Over a span of at least
    /// one interval, `rate * interval` is never more than the rise the
    /// series has seen, and the look-ahead ([`Series::ahead`]) is at most
    /// two intervals, so the projection never adds more than twice that.
    pub fn rate(&self, min_span: i64) -> Option<f64> {
        self.rate_of(Figure::Session, min_span)
    }

    /// The work moves with the login. Only the current live series can
    /// predict the session points it will use over the next look-ahead.
    pub fn session_rise(&self, live: Option<&ProfileName>, s: &Settings) -> f64 {
        if live.is_none() || self.name.as_ref() != live {
            return 0.0;
        }
        let span = i64::try_from(s.interval).unwrap_or(i64::MAX);
        self.rate(span).unwrap_or_default().max(0.0) * self.ahead(s.interval) as f64
    }

    /// Issue #3977: [`Series::rate`] over the figure `f` of each point: the
    /// session, the all-models week or one model's week, by the same rules.
    /// A weekly rate reads only points in the newest point's weekly window
    /// (reset times within [`SAME_WINDOW_SECS`], or a reset unknown and no
    /// fall), and is a rate only when it is finite and above 0: a fall
    /// within a window is a reset (issue #4031), not a rate of use.
    pub fn rate_of(&self, f: Figure, min_span: i64) -> Option<f64> {
        let last = self.points.back()?;
        let end = last.figure(f)?;
        let weekly = f != Figure::Session;
        let same = |first: &Fig| first.same_window(&end);
        let over = |first: &Point| {
            let start = first.figure(f).filter(|s| !weekly || same(s))?;
            let span = last.observation_span(first, min_span)?;
            let r = (end.used - start.used) / span as f64;
            (r.is_finite() && (!weekly || r > 0.0)).then_some(r)
        };
        // The whole series: from its oldest point in the newest's window.
        let oldest = self
            .points
            .iter()
            .find(|p| p.figure(f).is_some_and(|s| !weekly || same(&s)));
        let whole = oldest.and_then(over);
        let newest = self.points.iter().rev().nth(1).and_then(over);
        whole.into_iter().chain(newest).reduce(f64::max)
    }

    /// Issue #4036: the newest figure `f` the series holds, when it was read
    /// and the highest rate at which `f` rose between two points at least
    /// `min_span` seconds apart, for a login whose reads answer HTTP 429:
    /// what has not been seen since may have risen as fast as anything that
    /// was. Points that far apart give the highest rate between two
    /// neighbours, and it is never below [`Series::rate_of`]. A weekly rate
    /// reads only the newest figure's window. No rate when nothing rose, and
    /// `None` when no point holds the figure.
    pub fn steepest(&self, f: Figure, min_span: i64) -> Option<(i64, Fig, Option<f64>)> {
        let held = || self.points.iter().filter_map(|p| Some((p, p.figure(f)?)));
        let (last, end) = held().next_back()?;
        let mine = |x: &Fig| f == Figure::Session || x.same_window(&end);
        let over = |(a, x): (&Point, Fig), (b, y): (&Point, Fig)| {
            let r = (y.used - x.used) / b.observation_span(a, min_span)? as f64;
            (mine(&x) && mine(&y) && r.is_finite() && r > 0.0).then_some(r)
        };
        let rates = held().flat_map(|a| held().filter_map(move |b| over(a, b)));
        Some((last.at, end, rates.reduce(f64::max)))
    }

    /// Issue #3962: notes that a cycle begins at `t`. A second call with the
    /// same clock, or an earlier one, changes nothing.
    pub fn begin_cycle(&mut self, t: i64) {
        let (_, this) = self.cycles;
        if this.is_none_or(|a| t > a) {
            self.cycles = (this, Some(t));
        }
    }

    /// Issue #3962: how far ahead the projection looks, in seconds:
    /// `--interval` (`interval`) plus the length of the last cycle, as the
    /// no-room record allows for. A watch loop waits `--interval` after a
    /// cycle ends, so that length is the time from the start of the cycle
    /// before this one to this one's, less `interval`: none for a cycle
    /// woken early or the first of a process, and at most `interval`.
    pub fn ahead(&self, interval: u64) -> u64 {
        let gap = match self.cycles {
            (Some(before), Some(this)) => u64::try_from(this - before).unwrap_or(0),
            _ => 0,
        };
        interval.saturating_add(gap.saturating_sub(interval).min(interval))
    }
}

/// Issue #3977: one weekly figure of a reading and when its window resets.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Fig {
    pub used: f64,
    pub resets: Option<i64>,
}

impl Fig {
    /// Whether this weekly figure is of the window of the later one, `end`:
    /// reset times within [`SAME_WINDOW_SECS`], or one unknown and no fall.
    fn same_window(&self, end: &Self) -> bool {
        match (self.resets, end.resets) {
            (Some(a), Some(b)) => (a - b).abs() <= SAME_WINDOW_SECS,
            _ => self.used <= end.used,
        }
    }
}

/// Issue #3977: a reading's all-models week and its per-model weeks, one
/// slot per [`LimitModel::ALL`] entry. A label no model reads is not kept:
/// no rule reads it either.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Weeks {
    pub all: Option<Fig>,
    pub models: [Option<Fig>; 3],
}

impl Weeks {
    /// The weekly figures of probe `p`.
    pub fn of(p: &Probed) -> Self {
        Self::of_windows(&p.windows)
    }

    /// Issue #4035: the weekly figures of probe `p` that were read with it.
    /// A model's week kept from an earlier cycle is no point of the series:
    /// the rise since then would show as the rise of one cycle.
    pub(in crate::commands::profile::rotate) fn read(p: &Probed, measured_at: i64) -> Self {
        let mut w = p.windows.clone();
        (w.week_models).retain(|week| !model_evidence::kept(week, p, measured_at));
        Self::of_windows(&w)
    }

    /// The weekly figures of the windows `w`.
    pub fn of_windows(w: &Windows) -> Self {
        let fig = |used: f64, resets| used.is_finite().then_some(Fig { used, resets });
        let mut models = [None; 3];
        for mw in &w.week_models {
            if let Some(m) = LimitModel::parse(&mw.label)
                && let Some(i) = LimitModel::ALL.iter().position(|x| *x == m)
            {
                models[i] = fig(mw.used_percentage, mw.resets_at);
            }
        }
        Self {
            all: w.week.and_then(|w| fig(w.used, w.resets_at)),
            models,
        }
    }
}

/// Issue #3977: which figure of a [`Point`] a rate is read from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Figure {
    Session,
    Week,
    Model(LimitModel),
}

impl Point {
    /// The figure `f` of this point and when its window resets.
    pub(in crate::commands::profile::rotate) fn figure(&self, f: Figure) -> Option<Fig> {
        match f {
            Figure::Session => Some(Fig {
                used: self.session,
                resets: self.resets,
            }),
            Figure::Week => self.weeks.all,
            Figure::Model(m) => {
                let i = LimitModel::ALL.iter().position(|x| *x == m)?;
                self.weeks.models[i]
            }
        }
    }
}

/// Issue #3977: the live login's weekly figure projected `look` seconds
/// ahead, when that reaches `--week-at`: the largest of the all-models week
/// and each per-model week the decision reads (none that
/// `--overflow-ignores-model-week` names), each at its own rate from the
/// series ([`Series::rate_of`]) and by the session's [`projected`]. Issue
/// #4035: also `risen`, the week of a model that was not read in this cycle,
/// as it is judged (`model_evidence::risen`). `None` when no figure below
/// `--week-at` has a rate, or none reaches it.
pub fn week_ahead(
    series: &Series,
    live: &Probed,
    risen: Option<f64>,
    s: &Settings,
    (span, look): (i64, u64),
) -> Option<f64> {
    let week_at = f64::from(s.week_at);
    let weeks = Weeks::of(live);
    let models = LimitModel::ALL.into_iter().enumerate();
    let figures =
        (weeks.all.map(|f| (Figure::Week, f)).into_iter()).chain(models.filter_map(|(i, m)| {
            weeks.models[i]
                .filter(|_| live_no_room::counts(s, m))
                .map(|f| (Figure::Model(m), f))
        }));
    figures
        .filter(|(_, f)| f.used < week_at)
        .filter_map(|(figure, f)| {
            let r = series.rate_of(figure, span)?;
            Some(projected(f.used, r, look))
        })
        .chain(risen)
        .filter(|p| *p >= week_at)
        .reduce(f64::max)
}

/// Issue #3977: the projected figure, in per cent, at which a login has run
/// out. Readings are whole per cents, and the issue's live login answered
/// HTTP 429 after it read 99, so a login projected to read 99 at the next
/// reading has run out. At 100 a target at 98 per cent at the issue's 2
/// points a cycle sat on the boundary, and a second of clock decided it.
pub const RUNS_OUT_AT: f64 = 99.0;

impl Series {
    /// Issue #3977: whether a plan target with windows `w` would run out
    /// before the move after a move to it at `now`: a window the rules read
    /// (the session, the all-models week, or a model week that
    /// `--overflow-ignores-model-week` does not name) reaches
    /// [`RUNS_OUT_AT`] over the look-ahead ([`Series::ahead`]) at the live login `live`'s
    /// measured rate for that figure ([`Series::rate_of`], spans of at least
    /// `--interval`). The work moves with the swap, so the live login's rate
    /// is the one the target will see; the series holds no other login.
    ///
    /// A window whose reset is known and falls within the look-ahead is not
    /// judged: it is back to 0 before the next move. With no rate, or a
    /// series that is not `live`'s, nothing is passed over, as before.
    pub fn runs_out(
        &self,
        live: Option<&ProfileName>,
        c: &Measured,
        s: &Settings,
        now: i64,
    ) -> bool {
        let w = &c.windows;
        if live.is_none() || self.name.as_ref() != live {
            return false;
        }
        let span = i64::try_from(s.interval).unwrap_or(i64::MAX);
        let look = self.ahead(s.interval);
        let until = now.saturating_add(i64::try_from(look).unwrap_or(i64::MAX));
        let weeks = Weeks::of_windows(w);
        let session = w.session.map(|w| Fig {
            used: w.used,
            resets: w.resets_at,
        });
        let models = LimitModel::ALL.into_iter().enumerate();
        let figures = (session.map(|f| (Figure::Session, f)).into_iter())
            .chain(weeks.all.map(|f| (Figure::Week, f)))
            .chain(models.filter_map(|(i, m)| {
                weeks.models[i]
                    .filter(|_| live_no_room::counts(s, m))
                    .map(|f| (Figure::Model(m), f))
            }));
        figures
            .filter(|(_, f)| f.resets.is_none_or(|r| r > until))
            .any(|(figure, f)| {
                let r = self.rate_of(figure, span).filter(|r| *r > 0.0);
                r.is_some_and(|r| f.used + r * look as f64 >= RUNS_OUT_AT)
            })
    }
}

impl Series {
    /// Issue #3977: starts the series afresh after a move onto `to`, with
    /// the reading of `to` the cycle made in `probes` as its first point.
    /// Without it the next cycle has one point and no rate, so a target
    /// another host has just begun to use rises to its limit before the
    /// projection can see it. Only a read made in this cycle seeds the
    /// series (`made_read`); a stored or passive figure starts it empty.
    pub(in crate::commands::profile::rotate) fn after_move(
        &mut self,
        to: &ProfileName,
        probes: Option<&Probes>,
        measured_at: i64,
        t: i64,
    ) {
        self.clear();
        let Some((_, p)) = probes.and_then(|(_, o)| o.iter().find(|(n, _)| n == to)) else {
            return;
        };
        let read = made_read(p, measured_at)
            .then(|| read_at(p, measured_at))
            .flatten();
        if let (Some(at), Reading::Measured { session, .. }) = (read, p.reading) {
            let resets = p.windows.session.and_then(|w| w.resets_at);
            self.note_weeks(to, at, session, resets, Weeks::read(p, measured_at), t);
        }
    }

    /// Issue #4031: the allowance of `name` was reset, as its reading `p`
    /// shows, and figures from before `since` no longer count: a rate from
    /// them would hide the rise after the reset. A series that refused `p`
    /// for its lower session starts again. Otherwise only the weekly figures
    /// go, and the session keeps its rate. Nothing for a login the series is
    /// not of, such as the one a swap has just left.
    pub(in crate::commands::profile::rotate) fn after_reset(
        &mut self,
        name: &ProfileName,
        since: i64,
        p: &Probed,
    ) {
        let Some(last) = self.last_for(name) else {
            return;
        };
        let session = p.windows.session;
        if session.is_some_and(|w| contradicts(&last, w.used, w.resets_at)) {
            self.clear();
        }
        for point in self.points.iter_mut().filter(|point| point.at < since) {
            point.weeks = Weeks::default();
        }
    }
}
