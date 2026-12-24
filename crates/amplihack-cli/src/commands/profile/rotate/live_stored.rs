//! Issue #3702: the live re-read takes the rotator's own stored direct
//! reading (issue #3486) in place of a request, when that reading is newer
//! than the one the cycle measured. Issue #3392: the cycle's first read of
//! the live login now goes to the usage endpoint every cycle, because a
//! stored reading cannot see another host's use of the same login. That is
//! one request on the live login per cycle by design. The re-read still
//! avoids a second one, since a request on a login near its limit is what
//! draws a 429.
//!
//! A held 429 needs nothing here: the direct read declines locally under a
//! saved retry deadline and sends nothing (issue #3728), and the re-read
//! reports that 429 as its label. Read-only: nothing here takes a lock,
//! makes a request or writes.
//!
//! Issue #3774: a stored reading whose own reset has passed, or one taken
//! no later than a `profile switch` the cycle reads the live login for, is
//! not used in place of the read. [`held_live`] (issue #2889) is kept here
//! too, for the line budget of `live_fresh.rs`.

use super::super::super::cycle::Ctx;
use super::super::super::damp::is_429;
use super::super::super::decide::last_good::{last_good, session_reset};
use super::super::super::decide::{Probed, Reading, target};
use super::super::super::measure::ProbeLabel;
use super::super::super::observe::Measurement;
use super::outlook::{near, projected};
use super::read_at;
use super::series::{Fig, Figure, Held, Point, SESSION_WINDOW_SECS, Weeks, contradicts, stale_at};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::probe_limits::passive_max_age_from_env;
use crate::commands::profile::usage_passive;
use amplihack_utils::limit_model::LimitModel;

/// The stored direct reading of the live login `name`, as a reading of this
/// cycle, when it was taken after the live reading `m` measured, and is not
/// stale at `t` by one `interval`. `None` otherwise, and the
/// re-read then reads as before. Issue #3774: also `None` when the stored
/// reading's reset has passed by `t`, or it was taken at or before the
/// switch the cycle reads again for (`Ctx::switch_read`).
pub(super) fn newer_direct(
    ctx: &Ctx,
    name: &ProfileName,
    m: &Measurement,
    t: i64,
    interval: i64,
) -> Option<Probed> {
    let max_age = u64::try_from(interval).ok()?;
    let report = usage_passive::fresh_direct(ctx.store.root(), name, max_age, t)?;
    let at = report.observed_at?;
    let measured = m
        .probed
        .as_ref()
        .and_then(|(p, _)| read_at(p, m.measured_at));
    let before_switch = ctx.switch_read.is_some_and(|s| at <= s);
    if stale_at(at, t, interval) || measured.is_some_and(|m| at <= m) || before_switch {
        return None;
    }
    let mut p = Probed::from_report(&report);
    if super::forced::passed(ctx, &p, t) {
        return None;
    }
    // A direct read: never judged as a stale cached one (issue #1970).
    p.passive = false;
    p.carried = false;
    p.observed_at = Some(at);
    Some(p)
}

/// Issue #3702: the live login `name`'s last known session point and week
/// figure from the usage history, while the session window it was read in
/// can still be open at `t` ([`Point::open_at`]).
///
/// The series ([`super::Series`]) lives in memory and starts empty, so a
/// rotator restarted while its live login refuses reads (a saved 429 retry
/// deadline survives the restart, issue #3728) would otherwise have no last
/// known point: the swap-due rule could not apply and the cycle line would
/// lose the reading. The usage history is written every cycle and survives
/// the restart, so its newest point for the login stands in. It is dated by
/// its own observation time when it has one, never later than the batch
/// time, so it is never taken as newer than it is. The history keeps no
/// session reset time, so the point takes one from the login's stored
/// reading in `usage.json` when that shows it (`last_good::session_reset`); a point
/// whose session has reset by `t` is then no floor. Without one, the
/// five-hour bound alone closes its window. A point whose week has reset,
/// or a newest entry that is unusable, is not offered (`last_good`, L3,
/// L4).
///
/// Only while the series holds nothing for `name`, neither a point nor an
/// accepted reading. Once it does, it knows more than the history: a point
/// whose known reset has passed is no floor, and the history, which keeps
/// no reset time, must not bring it back. One read of the history; nothing
/// is written.
pub(in crate::commands::profile::rotate) fn restored(
    ctx: &Ctx,
    name: &ProfileName,
    t: i64,
) -> Option<(Point, f64)> {
    let series = &ctx.live_series;
    if series.last_for(name).is_some() || series.accepted(name).is_some() {
        return None;
    }
    let lg = last_good(ctx.store.root(), std::slice::from_ref(name), t).remove(name)?;
    let Reading::Measured { session, week } = lg.reading else {
        return None;
    };
    let at = lg.observed_at.map_or(lg.at, |o| o.min(lg.at));
    let point = Point {
        at,
        session,
        resets: session_reset(ctx.store.root(), name, at, t),
        ..Point::default()
    };
    (at <= t && point.open_at(t) && week.is_finite()).then_some((point, week))
}

/// Issue #3987: the live login `name`'s last good reading at `t`. First the
/// newer of its stored reading in `usage.json` ([`stored_full`]) and the
/// series' last point, each while its session window is open
/// (`Point::open_at`, the bound of `Series::last_known`); else the usage
/// history's ([`restored`]), which keeps the all-models week with no reset
/// time and no per-model weeks.
///
/// The live step adds no series point for a reading it judges exhausted,
/// so a figure at 100% reaches this only through the stored reading: the
/// rotator records every live read there, with its reset times and its
/// per-model weeks, and the cycle line shows it as `last`.
pub(in crate::commands::profile::rotate) fn last_reading(
    ctx: &Ctx,
    name: &ProfileName,
    t: i64,
) -> Option<Point> {
    let series = ctx.live_series.last_known(name, t);
    let newest = match (stored_full(ctx, name, t), series) {
        (Some(s), Some(p)) => Some(if s.at >= p.at { s } else { p }),
        (s, p) => s.or(p),
    };
    newest.or_else(|| {
        let (point, week) = restored(ctx, name, t)?;
        let all = Some(Fig {
            used: week,
            resets: None,
        });
        let weeks = Weeks { all, ..point.weeks };
        Some(Point { weeks, ..point })
    })
}

/// Issue #3987: the live login `name`'s stored reading in `usage.json` as a
/// point, with its session reset and its weekly figures, when it was taken
/// no later than `t` and its session window is still open at `t`. One read
/// of the file; nothing is written.
fn stored_full(ctx: &Ctx, name: &ProfileName, t: i64) -> Option<Point> {
    let max_age = u64::try_from(SESSION_WINDOW_SECS).ok()?;
    let report = usage_passive::fresh(ctx.store.root(), name, max_age, t)?;
    let at = report.observed_at?;
    let session = report.session.as_ref();
    let point = Point {
        at,
        session: session.map_or(0.0, |w| w.used_percentage),
        resets: session.and_then(|w| w.resets_at),
        weeks: Weeks::of(&Probed::from_report(&report)),
    };
    (at <= t && point.open_at(t)).then_some(point)
}

/// Issue #4103: the stored reading of the live login `name` that another
/// command took after `last`, the newest one the rotator knows of, and whether
/// it is a direct one. The status line writes old figures again with new
/// times, so its reading counts only next to a `last` that it does not
/// contradict (#2211), and it does not restart the age limit of [`last_due`].
fn stored_since(
    ctx: &Ctx,
    name: &ProfileName,
    last: Option<Point>,
    t: i64,
) -> Option<(Point, bool)> {
    let new = stored_full(ctx, name, t).filter(|s| last.is_none_or(|l| s.at > l.at))?;
    let max_age = u64::try_from(SESSION_WINDOW_SECS).ok()?;
    let direct = usage_passive::fresh_direct(ctx.store.root(), name, max_age, t).is_some();
    let old = |l: Point| {
        let week = |p: &Point| p.weeks.all.map(|w| w.used);
        contradicts(&l, new.session, new.resets) || week(&new) < week(&l)
    };
    (direct || last.is_some_and(|l| !old(l))).then_some((new, direct))
}

/// Issue #3962: why a swap off the live login is due on what is known of it
/// ([`last_due`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::commands::profile::rotate) struct Due {
    /// The session figure to decide on: at least `--session-at`, or the
    /// carried figure when a week alone makes the swap due.
    pub session: f64,
    pub week: f64,
    /// The time of the last good reading when the swap is due for its age
    /// alone (a 429 past the age limit, no rate to carry the session or a
    /// week within `--margin` of `--week-at` by), and `i64::MIN` when no
    /// reading is usable; `None` when a carried figure is near.
    pub aged: Option<i64>,
    /// Issue #4036: the least room now a target needs when the swap is due
    /// for the reading's age alone: `--margin` more than the login was last
    /// seen to have. 0 otherwise, and when no reading is usable.
    pub floor: u16,
}

/// Issue #3962: the last known session and week figures of the live login
/// `name`, when a swap off it is due on them at `t` although this cycle has
/// no reading of it to decide on; `None` when the login may stay. `week` is
/// the week figure to take with the series' last point, the series' own
/// when `None`. `failed` is the label of a live read that failed, `None`
/// for a stale reading that stands. `t` is the measurement's time, for the
/// walk and the live step alike, so both judge the stay at one instant.
///
/// Issue #4103: after an HTTP 429, a newer reading that another command
/// stored ([`stored_since`]) stands in for the last point, for the session
/// and for each week it holds.
///
/// - The last session figure is near `--session-at` ([`near`]). After a
///   failed read it is first carried to `t` at the series rate, when that
///   rises: a run of failed reads adds no point, so the figure alone would
///   give every cycle of the run the same answer while the login fills.
///   Issue #4036: after an HTTP 429 the rate is the highest the series saw
///   ([`Series::steepest`](super::Series::steepest)).
/// - Issue #4036: after an HTTP 429, the all-models week, or the week of a
///   model that `--models` names, carried to `t` the same way, reaches
///   `--week-at` within the look-ahead of the projection (`Series::ahead`).
/// - After an HTTP 429 with no such rate for the session, or for one of those
///   weeks whose last figure is within `--margin` of `--week-at`, a stay rests
///   on the reading only while it is no older than the age limit. A week is
///   read in whole per cents, so one about to run out can show no rise in the
///   few points of the series. A week that no point holds, or that was higher
///   in the last reading ([`last_weeks`]), has no rate. With no `--models` the
///   week of every model counts here, at its rate if it has one. The limit is the
///   passive-reading age limit (`AMPLIHACK_PROFILE_USAGE_PASSIVE_MAX_AGE_SECS`),
///   as for a swap target's reading, and never less than one cycle, the
///   look-ahead. Issue #4036: nothing shows then that the login is fuller
///   than it was, so a target needs more room than that ([`Due::floor`]).
/// - After an HTTP 429 with no usable reading (none held, or its session
///   window has closed since), the reading counts as older than the limit.
/// - The credit fallback is live because its plan windows are full, so its
///   plan figure is no swap point: on a 429 it is left on its failed-probe
///   move alone (issue #3879, `damp::must_leave`).
///
/// The walk asks this before it reads on (`walk_due::stays_on_429`), and the
/// live step asks it for the decision.
pub(in crate::commands::profile::rotate) fn last_due(
    ctx: &Ctx,
    name: &ProfileName,
    t: i64,
    week: Option<f64>,
    failed: Option<Option<ProbeLabel>>,
) -> Option<Due> {
    let (series, s) = (&ctx.live_series, &ctx.settings);
    let refused = failed.is_some_and(is_429);
    if refused && s.credit_fallback.is(name) {
        return None;
    }
    let span = i64::try_from(s.interval).unwrap_or(i64::MAX);
    let steepest =
        |f| (series.last_for(name).filter(|_| refused)).and_then(|_| series.steepest(f, span));
    let rate = if refused {
        steepest(Figure::Session).and_then(|(_, _, r)| r)
    } else {
        series.last_for(name).and_then(|_| series.rate(span))
    };
    let at = f64::from(s.session_at);
    let week = week.or_else(|| series.week()).filter(|w| w.is_finite());
    let known = (series.last_known(name, t).zip(week)).or_else(|| restored(ctx, name, t));
    let newer = (refused.then(|| stored_since(ctx, name, known.map(|(p, _)| p), t))).flatten();
    let direct = newer.filter(|(_, direct)| *direct).map(|(p, _)| p.at);
    let newer = newer.map(|(p, _)| p);
    let stood = known.map(|(_, w)| w).or(week);
    let newest = newer.map(|p| (p, p.weeks.all.map(|w| w.used).or(stood).unwrap_or(0.0)));
    let Some((last, week)) = newest.or(known) else {
        return refused.then_some(Due {
            session: at,
            week: week.unwrap_or(0.0),
            aged: Some(i64::MIN),
            floor: 0,
        });
    };
    let age = t.saturating_sub(last.at).max(0);
    // The reading whose age counts.
    let since = direct.or(known.map(|(p, _)| p.at)).unwrap_or(last.at);
    let ahead = series.ahead(s.interval);
    let now = last.session + failed.map_or(0.0, |_| rate.unwrap_or(0.0).max(0.0) * age as f64);
    let limit = passive_max_age_from_env().0.max(ahead);
    let near = near(now, rate, s, ahead);
    // The weeks: each from its own newest point, with what it is carried to,
    // and, past the age limit, as the last reading has it.
    let weeks = || std::iter::once(Figure::Week).chain(LimitModel::ALL.map(Figure::Model));
    let named = |f: &Figure| !matches!(f, Figure::Model(m) if !s.models.contains(*m));
    let open = |f: &Fig| f.resets.is_none_or(|r| r > t);
    let stored = |f: Figure| Some((newer?.at, newer?.figure(f).filter(open)?));
    let point = |f: Figure| {
        let held = steepest(f).filter(|(_, w, _)| open(w));
        let (read, w) = stored(f).or(held.map(|(at, w, _)| (at, w)))?;
        let on = t.abs_diff(read).saturating_add(ahead);
        let rate = held.and_then(|(_, _, r)| r);
        Some((w.used, rate.map(|r| projected(w.used, r, on))))
    };
    let late = refused && t.saturating_sub(since).max(0).unsigned_abs() > limit;
    let read = late.then(|| last_weeks(ctx, name, t)).flatten();
    let read = |f: Figure| match stored(f) {
        Some((_, w)) => Some(w.used),
        None => Some(read?.figure(f).filter(open)?.used),
    };
    let week_at = f64::from(s.week_at);
    let full = (weeks().filter(named).filter_map(|f| point(f)?.1))
        .filter(|w| *w >= week_at)
        .reduce(f64::max);
    let flat = |f: Figure| {
        let used = match (point(f), read(f)) {
            // Seen to rise, so `full` answers for it.
            (Some((p, Some(_))), r) if named(&f) && r.is_none_or(|r| r <= p) => return false,
            (Some((p, on)), r) => on.unwrap_or(p).max(r.unwrap_or(p)),
            (None, r) => r.unwrap_or(0.0),
        };
        used >= week_at - f64::from(s.margin)
    };
    let counted = |f: &Figure| s.models.is_empty() || named(f);
    let too_old = late && (rate.is_none() || weeks().filter(counted).any(flat));
    let aged = (!near && full.is_none()).then_some(since);
    let floor = || {
        let seen = weeks().flat_map(|f| [point(f).map(|(used, _)| used), read(f)]);
        let seen = Reading::Measured {
            session: last.session,
            week: seen.flatten().fold(week, f64::max),
        };
        target::relief_floor(target::live_room(&seen, false), s.margin)
    };
    (near || too_old || full.is_some()).then(|| Due {
        session: if near || aged.is_some() {
            at.max(last.session)
        } else {
            now
        },
        week: full.map_or(week, |w| w.max(week)),
        aged,
        floor: aged.map_or(0, |_| floor()),
    })
}

/// Issue #4036: the weeks of the live login `name` as last known, each
/// model's among them, also after a direct read that gave no such week: from
/// the reading the watch keeps of the login or, after a restart, from the
/// stored one ([`stored_full`]). [`last_due`] takes them for a week that no
/// newer stored reading holds (issue #4103).
fn last_weeks(ctx: &Ctx, name: &ProfileName, t: i64) -> Option<Point> {
    let kept = ctx.stored.kept(name).map(|(_, p)| Point {
        weeks: Weeks::of(p),
        ..Point::default()
    });
    kept.or_else(|| stored_full(ctx, name, t))
}

/// Issue #3962, review finding 1: the time of the live login's last good
/// reading when a 429 stay on it ends at `t` for that reading's age alone
/// (`i64::MIN` when none is usable); `None` otherwise.
pub(in crate::commands::profile::rotate) fn aged(
    ctx: &Ctx,
    name: &ProfileName,
    t: i64,
    label: Option<ProbeLabel>,
) -> Option<i64> {
    last_due(ctx, name, t, None, Some(label)).and_then(|d| d.aged)
}

/// Issue #2889: the cached probe `cached` with the held reading `h` in place
/// of its figures. The source, the login and the window shapes are the
/// cached probe's. Use the held session and aggregate figures, their resets
/// and the held reading's time, so history records its real age.
/// Clear `carried` so `fresh::read_at` can use that time.
///
/// A window the cached probe did not read is not invented: a login with no
/// session window keeps none, so no session limit is claimed for it.
pub(super) fn held_live(cached: &Probed, h: &Held) -> Probed {
    let mut p = cached.clone();
    let aggregate = Reading::Measured {
        session: h.session,
        week: h.week,
    };
    if let Some(w) = p.windows.session.as_mut() {
        w.used = h.session;
        w.resets_at = h.resets;
    }
    if let Some(w) = p.windows.week.as_mut() {
        w.used = h.week;
        w.resets_at = h.week_resets;
    }
    p.reading = p.with_model_weeks(aggregate);
    p.observed_at = Some(h.at);
    p.carried = false;
    p
}
