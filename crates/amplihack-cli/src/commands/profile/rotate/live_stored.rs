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
use super::super::super::decide::{Probed, Reading};
use super::super::super::measure::ProbeLabel;
use super::super::super::observe::Measurement;
use super::outlook::near;
use super::read_at;
use super::series::{Held, Point, stale_at};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::probe_limits::passive_max_age_from_env;
use crate::commands::profile::usage_passive;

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
    };
    (at <= t && point.open_at(t) && week.is_finite()).then_some((point, week))
}

/// Issue #3962: the last known session and week figures of the live login
/// `name`, when a swap off it is due on them at `t` although this cycle has
/// no reading of it to decide on; `None` when the login may stay. `week` is
/// the week figure to take with the series' last point, the series' own
/// when `None`. `failed` is the label
/// of a live read that failed, `None` for a stale reading that stands.
///
/// - The last session figure is near `--session-at` ([`near`]). After a
///   failed read it is first carried to `t` at the series rate, when that
///   rises: a run of failed reads adds no point, so the figure alone would
///   give every cycle of the run the same answer while the login fills.
/// - After an HTTP 429, a stay rests on the figure only while it is no older
///   than the passive-reading age limit, as a swap target's reading does
///   (`AMPLIHACK_PROFILE_USAGE_PASSIVE_MAX_AGE_SECS`), with a rate or none: a
///   rate taken while the login was little used says nothing about the
///   minutes since.
///
/// The walk asks this before it reads on (`walk_due::stays_on_429`), and the
/// live step asks it for the decision.
pub(in crate::commands::profile::rotate) fn last_due(
    ctx: &Ctx,
    name: &ProfileName,
    t: i64,
    week: Option<f64>,
    failed: Option<Option<ProbeLabel>>,
) -> Option<(f64, f64)> {
    let (series, s) = (&ctx.live_series, &ctx.settings);
    // Issue #3879: the credit fallback is live because its plan windows are
    // full, so its plan figure is no swap point. On a 429 it is left on its
    // failed-probe move alone (`damp::must_leave`).
    if failed.is_some_and(is_429) && s.credit_fallback.is(name) {
        return None;
    }
    let span = i64::try_from(s.interval).unwrap_or(i64::MAX);
    let rate = series.last_for(name).and_then(|_| series.rate(span));
    let (last, week) = (series.last_known(name, t))
        .zip(week.or_else(|| series.week()).filter(|w| w.is_finite()))
        .or_else(|| restored(ctx, name, t))?;
    let age = t.saturating_sub(last.at).max(0);
    let (mut now, mut too_old) = (last.session, false);
    if let Some(label) = failed {
        now += rate.unwrap_or(0.0).max(0.0) * age as f64;
        let (limit, _) = passive_max_age_from_env();
        too_old = is_429(label) && age.unsigned_abs() > limit;
    }
    let ahead = series.ahead(s.interval);
    (near(now, rate, s, ahead) || too_old).then_some((last.session, week))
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
