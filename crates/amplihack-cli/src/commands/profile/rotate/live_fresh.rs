//! Issue #2211: the live login's reading freshness and the projected swap.
//! Not to be confused with `live_refresh.rs` (#1753), which refreshes the
//! live login's credentials; this module only reads usage again and never
//! touches a credential.
//!
//! Once per cycle, after the measurement and before the target gate,
//! [`step`] (never for a live login in the auto-switch `exclude` list,
//! issue #2218, nor for the platform tier):
//!
//! - reads the live login again when its cached (passive) reading is frozen
//!   (the same session and week figures on [`FROZEN_CYCLES`] cycles after
//!   the first, with a session above 0), when its reading is older than one
//!   `--interval` (R1, R1b), or when it is below the last re-read after a
//!   re-read that disagreed with it (the cached source is behind); the
//!   re-read reads `~/.claude` with no token refresh (`Ctx::reread_live`).
//!   A direct reading is never frozen and restarts the frozen count:
//!   identical direct figures are an idle login. A failed re-read leaves the
//!   count as it was, so a frozen reading is read again each cycle;
//! - also reads it again when a cached (passive) figure contradicts the
//!   last accepted point: lower in the same session window, or from an
//!   earlier one (`series::contradicts`). Use never falls within one window, so
//!   only a later session reset time (`Point::resets`, compared by
//!   `series::window`) makes a lower figure a new window. A newer observation
//!   time does not: the status line rewrites old figures with new times;
//! - projects the session use one interval ahead from a short in-memory
//!   [`Series`] whose points span at least one `--interval`, and decides on
//!   the projection when it reaches `--session-at` (R2);
//! - decides a still-stale live reading on the larger of `--session-at` and
//!   the last known session use when the last known point was near the
//!   threshold (R2b: within `--margin`, or reaching it one interval ahead at
//!   the series rate; [`near`]; after a failed read, carried to the cycle's
//!   clock at that rate, `stored::last_due`), so it never falls. For a failed
//!   probe the same substitution makes a swap due at once (issue #3702): a
//!   target that beats the substituted figure is taken without damping,
//!   and otherwise the failed-probe rules apply (`outlook::on_failed`).
//!   The last known point counts only while its session window can still
//!   be open ([`Series::last_known`]); after a restart, from the usage
//!   history under the same bound (`stored::restored`).
//!
//! Issue #2889: a cycle decides on the freshest reading it holds for the
//! live login, ranked by how the reading was obtained and not by the
//! observation time a cache carries. First, a reading taken from the usage
//! source in this cycle: a direct probe, or a re-read above that succeeded.
//! Second, the last reading the step accepted ([`Series::held`]), while both
//! its windows can still be open. Third, this cycle's own cached reading.
//! Rank two stands in for rank three only when the step has already judged
//! the cached reading stale and could read nothing in its place, and only
//! when the held reading is no lower on either window, so the view of the
//! login never falls to a figure the cycle has reason to doubt. There is no
//! [`near`] test on this path: a held reading is a measurement of this
//! login, not a projection, so it reaches the whole decision, the capacity
//! room and the `live_room` bit the usage-limit wait reads. The substituted
//! reading keeps its own reading time, so the usage history records it by
//! its age and the log says how old it is (`log::Shown::cached`).
//!
//! Issue #3458: the held reading is not a fallback for a failed re-read. A
//! re-read that was made and failed ([`Reread::Failed`]) never substitutes
//! the held reading for the stale figures; it ends the step on one of the
//! outcomes below. The held reading stands in only when no re-read could be
//! made ([`Reread::Skipped`]: no hook, or `rotate stop`); the lane tests in
//! `tests_issue_2889_cycle` pass no hook for that reason. A kept login's
//! persistent re-read failure is recorded in the log only (the `kept_live`
//! line each cycle), not in the advisory file: the cycle is a stay.
//!
//! Issue #3488: a live login with an active spend or limit block in the
//! ledger is known to have no room, so after a failed re-read the cycle's
//! decision, made with that block counted as no room, stands: a swap to a
//! usable target, else the no-room ALERT. No `kept_live` line is written for
//! it. A block on an overflow profile is not counted as no room by the
//! decision, so it does not end the keep.
//!
//! Issue #3489: with no block, the cycle weighs the high-use evidence #3413
//! weighs after a failed probe in the hold, on the readings it already has
//! (`failed_reread::on_evidence`). With evidence it decides as for a live
//! login at its threshold, and a swap ends its line with the evidence. With
//! none, or when that decision is a stay, the login is kept for the cycle
//! (`fresh_msg::kept_live`) and the next cycle reads again.
//!
//! Issue #3774: the live login is also read again, whatever the reading's
//! age, when a window at its threshold has a reset that has passed, when a
//! window at 100% states no reset, or on the first cycle after `profile
//! switch` or `profile switch --none` (`forced::why`). This covers a full
//! (`Exhausted`) reading too, which the tests above never reach. After a
//! failed read the figures of a passed window are no evidence
//! (`failed_reread::after`).
//!
//! Issue #3804: after the `STALE_LIVE` line, one line names the source that
//! answered, its figures and its observation time (`fresh_msg::answered`).
//! After a failed re-read, readings that repeat the last accepted figures
//! are noted as before, and decide on the larger of the series' one-interval
//! projection and the projection to the clock from the first reading after
//! the failures, whose rate may be the rise across them (`gap::repeat`).
//!
//! The live re-read runs after the measurement and is dated then, but it
//! never makes the cycle's own target readings stale: the target gate caps
//! the live reading time at the measurement's start (`fresh::settle`).
//!
//! The figures only change the decision, through [`Outlook`] on the cycle's
//! context, which `decide_with` reads. They reach the decision rule's
//! threshold row only ([`with_outlook`]): the overflow
//! rules always run on the reading as measured. The ledger, the history and
//! the log lines keep the reading as measured. `Point`, [`Series`] and
//! [`Outlook`] hold a profile name, times and percentages only: never a
//! token, an account id, an email or a path. Nothing here is persisted.
//! See "Rotate live reading freshness" in docs/reference/profile-command.md.

use super::super::cycle::Ctx;
use super::super::decide::{Probed, Reading};
use super::super::fresh_msg;
use super::super::measure;
use super::super::observe::{Measurement, Snap, decide_with};
use super::read_at;
use crate::commands::profile::ProfileError;
use crate::commands::profile::name::ProfileName;

#[path = "live_series.rs"]
mod series;
pub use series::{Held, Point, Series, Window, week_resets, window};
use series::{session_resets, stale_at};
use stored::held_live;
// Used inside the series and the step; the tests check them on their own.
#[cfg(test)]
pub use series::{MAX_POINTS, SAME_WINDOW_SECS, SESSION_WINDOW_SECS, contradicts};

/// Unchanged cycles after which a cached (passive) live reading is frozen:
/// the third identical cached reading in a row.
pub const FROZEN_CYCLES: u32 = 2;

#[path = "live_failed_reread.rs"]
mod failed_reread;
#[path = "live_forced.rs"]
mod forced;
#[path = "live_gap.rs"]
mod gap;
#[path = "live_outlook.rs"]
mod outlook;
#[path = "live_stored.rs"]
mod stored;
pub use outlook::{Basis, Outlook, projected, with_outlook};
pub(in crate::commands::profile::rotate) use stored::{aged, last_due, restored};
// Used inside the outlook and `stored`; the tests check them on their own.
#[cfg(test)]
pub use outlook::{map_reason, near};

/// The live freshness step for `m`, decided on `snap`. Sets
/// `ctx.live_outlook`, updates `ctx.live_series`, makes at most one live
/// re-read (logged as [`fresh_msg::STALE_LIVE`]) and decides again when
/// anything changed. The failed live probe count is unchanged.
pub(in crate::commands::profile::rotate) fn step(
    ctx: &mut Ctx,
    snap: &Snap,
    mut m: Measurement,
) -> Result<Measurement, ProfileError> {
    (ctx.live_outlook, ctx.switch_read) = (None, None);
    // Issue #2218: an excluded live login is never read again, whatever its
    // probe reads (`Snap::measured_live`, the `config::excluded_from` rule
    // the snapshot applied). This does not rely on `Probed::excluded()`
    // being `Exhausted`.
    let name = match snap.measured_live() {
        Some(n) if !snap.platform_live() && snap.ended_owner.is_none() => n.clone(),
        _ => {
            ctx.live_series.clear();
            return Ok(m);
        }
    };
    let Some((probe, probes)) = m.probed.clone() else {
        return Ok(m);
    };
    let t = (ctx.now)();
    let interval = i64::try_from(ctx.settings.interval).unwrap_or(i64::MAX);
    let mut live = probe.clone();
    let mut still_stale = false;
    let forced = forced::why(ctx, &probe, t)?; // Issue #3774.
    if let Reading::Measured { session, week } = probe.reading {
        let aggregate = probe.windows.week.map_or(week, |w| w.used);
        let unchanged = ctx
            .live_series
            .seen(&name, session, aggregate, probe.passive);
        // Only a cached (passive) figure can be frozen. A direct reading was
        // read from the usage source in this cycle: identical direct figures
        // are an idle login, and a re-read by the same method seconds later
        // could only agree, or fail and discard the reading just taken.
        let frozen = probe.passive && session > 0.0 && unchanged >= FROZEN_CYCLES;
        let old = read_at(&probe, m.measured_at).is_none_or(|a| stale_at(a, t, interval));
        let behind = ctx
            .live_series
            .still_behind(&name, &probe, m.measured_at, t, interval);
        let regressed = read_at(&probe, m.measured_at)
            .zip(ctx.live_series.last_for(&name))
            .is_some_and(|(at, last)| at < last.at);
        // A cached figure lower than the last point in the same window (or
        // an unknown one), or from an earlier window, is stale, however new
        // its observation time.
        let contradicted = probe.passive
            && ctx
                .live_series
                .last_for(&name)
                .is_some_and(|last| series::contradicts(&last, session, session_resets(&probe)));
        if frozen || old || behind || regressed || contradicted || forced.is_some() {
            match reread_live(ctx, &name, t, interval, &mut m) {
                Reread::Fresh(p) => {
                    let figures = match p.reading {
                        Reading::Measured { session, week } => {
                            Some((session, p.windows.week.map_or(week, |w| w.used)))
                        }
                        _ => None,
                    };
                    ctx.live_series.after_reread((session, aggregate), figures);
                    live = p;
                }
                // Issue #3458: the live login was read again and the read
                // failed, so the held reading never stands in. Issue #3488:
                // a login with an active recorded block, counted as no room,
                // keeps the cycle's decision. Issue #3489: otherwise high-use
                // evidence decides as at the threshold. Else the login stays
                // live this cycle and the next cycle reads again.
                // Issue #3774: a passed reset's figures are no evidence.
                Reread::Failed => {
                    ctx.live_series.after_reread((session, week), None);
                    gap::open(&mut ctx.live_series, &name); // Issue #3804.
                    let stale = Some((session, week));
                    return failed_reread::after(ctx, snap, &name, t, stale, forced, m);
                }
                // No read could be made (no hook, or `rotate stop`).
                Reread::Skipped => {
                    ctx.live_series.after_reread((session, week), None);
                    forced::not_read(ctx);
                    still_stale = true;
                }
            }
        }
    } else if forced.is_some() {
        // Issue #3774: a full (`Exhausted`) reading, read again only for a
        // reason `forced::why` gives; a failed read keeps it unless its
        // reset has passed.
        match reread_live(ctx, &name, t, interval, &mut m) {
            Reread::Fresh(p) => live = p,
            Reread::Failed => return failed_reread::after(ctx, snap, &name, t, None, forced, m),
            Reread::Skipped => forced::not_read(ctx),
        }
    }
    // Issue #2889: nothing could be read from the usage source this cycle,
    // so the cycle falls back to the freshest reading it holds rather than
    // to the cached figures the step has just judged stale. The held reading
    // stands in only while both its windows can still be open and it is no
    // lower than the stale figures on either, so a substitution never grants
    // room the login lacks and never hides use it has made.
    let mut held = None;
    if still_stale
        && let Reading::Measured { session, week } = probe.reading
        && let Some(h) = ctx.live_series.held(&name, t)
        && h.session >= session
        && h.week >= week
    {
        live = held_live(&probe, &h);
        held = Some(h);
    }
    let s = &ctx.settings;
    let at = f64::from(s.session_at);
    // A rate needs points at least one interval apart (`Series::rate`).
    let span = interval;
    let basis = match live.reading {
        Reading::Measured { session, week } if !still_stale => {
            let read = read_at(&live, m.measured_at);
            let resets = session_resets(&live);
            // Issue #3804: a repeat after a failed re-read is still noted.
            let figures = (session, live.windows.week.map_or(week, |w| w.used));
            let series = &mut ctx.live_series;
            let repeat = read.and_then(|_| gap::repeat(series, &name, figures, resets, t, span));
            if let Some(read) = read {
                // Issue #2889: only a reading the series accepted is held;
                // one it refused as stale must never stand in later.
                // A re-read finishes after `t`, so the series is told the
                // clock as it is after the read (issue #3458).
                // Held figures use the aggregate reset. Model observations
                // are carried separately, with their own reset times.
                let added =
                    (ctx.live_series).note(&name, read, session, resets, (ctx.now)().max(t));
                gap::noted(&mut ctx.live_series, &name, added, span);
                if added && let Reading::Measured { week, .. } = live.aggregate_reading() {
                    ctx.live_series.hold(
                        &name,
                        Held {
                            at: read,
                            session,
                            week,
                            resets,
                            week_resets: week_resets(&live),
                        },
                    );
                }
            }
            let rate = (ctx.live_series.rate(span)).filter(|r| *r > 0.0 && session < at);
            // Issue #3804: a repeat takes the larger, never below the series.
            let look = ctx.live_series.ahead(s.interval); // Issue #3962.
            let ahead = rate.map(|r| projected(session, r, look));
            (repeat.into_iter().chain(ahead).reduce(f64::max))
                .filter(|p| *p >= at)
                .map(|p| (p, week, Basis::Projected))
        }
        Reading::Exhausted { .. } => None,
        // A failed or still-stale reading: never decided on less than the
        // last known session use while its window can be open; after a
        // restart, the history's (`stored::restored`, issue #3702).
        other => {
            let stale = match other {
                Reading::Measured { session, .. } => session,
                _ => at,
            };
            // Issue #2889: a substitution takes the held reading's week.
            let week = held.map_or_else(|| ctx.live_series.week(), |h| Some(h.week));
            // Issue #3962: carried to the measurement's time, as the walk judges.
            let failed = (other == Reading::Failed).then_some(m.seen.extra.live_label);
            stored::last_due(ctx, &name, m.measured_at, week, failed)
                .map(|d| (at.max(d.session).max(stale), d.week, Basis::Substituted))
        }
    };
    ctx.live_outlook = basis.map(|(session, week, basis)| Outlook {
        name,
        session,
        week,
        basis,
        evidence: None,
    });
    if ctx.live_outlook.is_none() && live == probe {
        return Ok(m);
    }
    // Issue #2910: the cycle's own `Extra`, so the step decides on the same
    // last good readings as the measurement did.
    let mut again = decide_with(ctx, snap, live, probes, m.measured_at, &m.seen.extra)?;
    debug_assert_eq!(
        again.failed, m.failed,
        "the live step counts the live probe once"
    );
    again.fresh_lines = std::mem::take(&mut m.fresh_lines);
    Ok(again)
}

/// The outcome of [`reread_live`].
enum Reread {
    /// No read may be made: no hook, or `rotate stop`.
    Skipped,
    /// A read was made and failed, or is older than the cycle may use.
    Failed,
    /// A fresh direct reading.
    Fresh(Probed),
}

/// One direct re-read of the live login `name` in `~/.claude`, by
/// `ctx.reread_live` (never the profile directory's copy, and never a token
/// refresh), after the [`fresh_msg::STALE_LIVE`] line, timed at `t`; or,
/// issue #3702, its stored direct reading when newer than the measured one
/// (`stored::newer_direct`). [`Reread::Skipped`] when no read may be made,
/// or, after a [`fresh_msg::failed`] line, [`Reread::Failed`] when the read
/// failed or is too old. Issue #3458: the read is dated when it completes,
/// after `t`, so the future bound is the clock after the read.
fn reread_live(
    ctx: &Ctx,
    name: &ProfileName,
    t: i64,
    interval: i64,
    m: &mut Measurement,
) -> Reread {
    let Some(reread) = ctx.reread_live else {
        return Reread::Skipped;
    };
    if ctx.stopping() {
        return Reread::Skipped;
    }
    m.fresh_lines.push(fresh_msg::STALE_LIVE.to_string());
    let (mut p, label, source) = match stored::newer_direct(ctx, name, m, t, interval) {
        Some(p) => (p, None, fresh_msg::Source::Stored),
        None => {
            let (p, label) = reread(ctx, name, measure::timeout_quiet());
            (p, label, fresh_msg::Source::Direct)
        }
    };
    m.fresh_lines.push(fresh_msg::answered(name, source, &p));
    m.seen.extra.live_label = label;
    let failed = p.reading == Reading::Failed || p.unknown || p.still_running || p.carried;
    let after = (ctx.now)().max(t);
    // The re-read has just run, so a missing observation time means now.
    let at = p.observed_at.unwrap_or(after);
    let older = ctx
        .live_series
        .last_for(name)
        .is_some_and(|last| at < last.at);
    if failed || at < t.saturating_sub(interval) || at > after || older {
        m.fresh_lines.push(fresh_msg::failed(name));
        return Reread::Failed;
    }
    // A re-read is a direct read made in this cycle.
    p.observed_at = Some(at);
    p.carried = false;
    p.passive = false;
    if let Some((old, _)) = &m.probed {
        super::super::observe::model_evidence::reread(ctx, name, old, &mut p, m, after);
    }
    Reread::Fresh(p)
}
