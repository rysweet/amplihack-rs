//! Issue #1870: the freshness gate. A swap target chosen by its reading is
//! accepted only when that reading is fresh: taken no more than
//! [`MAX_READING_AGE_SECS`] ago, not earlier than the live login's reading
//! (taken as no later than when the cycle started measuring, [`live_time`]),
//! not earlier than the last swap or the start of the previous cycle's
//! measurement (issue #3181), and, for a login in the ledger's `swapped_away`
//! or the ledger's `previous` (the login the last swap left, issue #2211),
//! strictly after the swap away from it. A stale target is read again, by
//! the user's probe method (`AMPLIHACK_PROFILE_USAGE_PROBE`) with passive
//! readings off, and the decision is made again on the new figures. See
//! "Rotate reading freshness and swap-back damping" in docs/reference/profile-command.md.
//!
//! The gate writes nothing; its lines go to [`Measurement::fresh_lines`].

use super::cycle::Ctx;
use super::decide::target::{NoMove, Unfit, fit};
use super::decide::target_confirm::{
    Facts, Limit, Step, Unconfirmed, Why, confirmation_spent, next,
};
use super::decide::target_msg::{blocked, reject};
use super::decide::target_seen::Extra;
use super::decide::{Decision, Measured, Probed, Reading, Reason};
use super::fresh_msg;
use super::measure::{self, ProbeLabel};
use super::observe::{Measurement, Snap, decide_with};
use crate::commands::profile::ProfileError;
use crate::commands::profile::name::ProfileName;
use std::collections::BTreeSet;
use std::time::{Duration, Instant};

#[path = "live_fresh.rs"]
pub(in crate::commands::profile) mod live;
#[path = "fresh_reread.rs"]
mod reread;
#[cfg(test)]
pub(super) use reread::{configured_env, recent, reread_env};
// Issue #3505: when a reading was taken, for `spend_blocks::window_reset`.
pub(super) use reread::taken_at;
pub use reread::{reread_as_configured, reread_live_as_configured};

/// The oldest a target's reading may be. It equals the default passive
/// age (`DEFAULT_PASSIVE_MAX_AGE_SECS`) and the usage history's limit, so a
/// passive reading accepted by default is never too old on age alone.
pub const MAX_READING_AGE_SECS: i64 = 300;

/// The most re-reads one cycle makes to confirm a target (not #3558's).
pub const MAX_REREADS_PER_CYCLE: usize = 3;

/// Reads one candidate again, within the given deadline;
/// [`reread_as_configured`] outside tests. The deadline is what is left of the
/// gate's one time limit (see [`gate`]), never a fresh probe deadline per
/// read. Issue #2910: with the label of a read that said nothing.
pub type RereadFn = fn(&Ctx, &ProfileName, Duration) -> (Probed, Option<ProbeLabel>);

/// Whether the gate may read a stale target again.
///
/// The mode and [`Ctx`]'s `reread` hook are both needed: the hook says
/// whether this context can read at all (`None` in `Ctx::new`, so tests
/// never reach a live read), and the mode says whether this call may
/// (revalidation runs under the lock on the same context). `Never` takes
/// precedence: no read is made even with a hook. `Allowed` with no hook
/// makes a stale target unknown, with no read and no log line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reread {
    /// Unlocked: read it again.
    Allowed,
    /// Under the lock (revalidation): never read; a stale target is unknown.
    Never,
}

/// When `p` was read: its `observed_at` for a passive reading, else
/// `measured_at` for a read made in this cycle. `None` for a result carried
/// from an earlier cycle and for a still-running, unknown or failed probe.
pub fn read_at(p: &Probed, measured_at: i64) -> Option<i64> {
    if p.carried || p.still_running || p.unknown || p.reading == Reading::Failed {
        return None;
    }
    Some(p.observed_at.unwrap_or(measured_at))
}

/// The live reading time the gate compares targets with: the live probe's
/// reading time ([`read_at`]), but never later than `measured_at`, when the
/// cycle started measuring. `None` when the live probe has no reading time.
///
/// The cap is for the issue #2211 live re-read. It runs after the
/// measurement, so it is dated after `measured_at`, while a target read
/// directly in the same measurement is dated `measured_at`. Without the cap
/// every such target would be "older than the live reading" whenever the
/// measurement crossed a second boundary: one more usage read per target,
/// and a false `no-capacity` ALERT when that read failed. A target passive
/// reading taken before the measurement is still older than the live
/// reading, as it is next to a direct live read.
pub fn live_time(live: &Probed, measured_at: i64) -> Option<i64> {
    read_at(live, measured_at).map(|at| at.min(measured_at))
}

/// Whether a reading taken at `read_at` is stale `now`: no reading time,
/// more than [`MAX_READING_AGE_SECS`] old, strictly older than the live
/// reading (`None` when the live probe failed), or, for a damped login, not
/// strictly later than `damped_at`.
pub fn stale(
    read_at: Option<i64>,
    live_read_at: Option<i64>,
    damped_at: Option<i64>,
    now: i64,
) -> bool {
    let Some(at) = read_at else {
        return true;
    };
    now.saturating_sub(at) > MAX_READING_AGE_SECS
        || live_read_at.is_some_and(|live| at < live)
        || damped_at.is_some_and(|d| at <= d)
}

/// The target of a swap chosen by reading; `None` for `overflow-in`, whose
/// target is chosen by tier, and for a stay or an ALERT.
pub fn gated_target(d: &Decision) -> Option<&ProfileName> {
    match d {
        Decision::Swap { to, reason } => match reason {
            Reason::Threshold
            | Reason::Upgrade
            | Reason::PlanRoom
            | Reason::FailedProbe
            | Reason::OverflowOut
            | Reason::Projected => Some(to),
            Reason::OverflowIn => None,
        },
        Decision::Stay | Decision::Alert => None,
    }
}

/// Confirms the chosen target once, including a fresh passive target, using
/// the configured direct reader. Issue #2820 permits a recent reading when
/// the swap is due (#3691, `reread::due`) and confirmation is unavailable.
/// A stored model week at or above `week_at`, no known per-model week (issue
/// #3347), or more use than the live login's reading (issue #3724) excludes
/// that exception. Locked revalidation reuses confirmation or the due-swap
/// acceptance; it never reads another target. The existing budget and stop
/// handling apply. Ledger read failures remain errors; standing blocks add no
/// probe and the failed live count is unchanged.
pub fn gate(
    ctx: &Ctx,
    snap: &Snap,
    m: Measurement,
    mode: Reread,
) -> Result<Measurement, ProfileError> {
    let decision = m.decision.clone();
    let mut m = settle(
        ctx,
        m,
        mode,
        measure::timeout_quiet(),
        |live, probes, extra, at| decide_with(ctx, snap, live, probes, at, extra),
    )?;
    m.fresh_lines.extend(blocked(&m.seen, &decision));
    Ok(m)
}

/// The other logins' probes, by name.
type Probes = Vec<(ProfileName, Probed)>;

/// [`gate`] with the re-reads' total time limit and the decision passed in
/// ([`measure::timeout_quiet`] and [`decide_with`] outside tests), so a test
/// can check the cap and the time limit.
pub(super) fn settle(
    ctx: &Ctx,
    m: Measurement,
    mode: Reread,
    budget: Duration,
    decide: impl FnMut(Probed, Probes, &Extra, i64) -> Result<Measurement, ProfileError>,
) -> Result<Measurement, ProfileError> {
    let started = Instant::now();
    settle_timed(ctx, m, mode, budget, || started.elapsed(), decide)
}

/// [`settle`] with the time spent so far passed in as `spent`, which
/// `settle` answers from the clock (issue #3008). The time limit is a rule
/// about that figure alone: each read gets `budget` less what is spent, and
/// none is started once nothing is left. A test supplies a figure its fake
/// read advances, so it states the rule exactly and waits for nothing.
pub(super) fn settle_timed(
    ctx: &Ctx,
    mut m: Measurement,
    mode: Reread,
    budget: Duration,
    mut spent: impl FnMut() -> Duration,
    mut decide: impl FnMut(Probed, Probes, &Extra, i64) -> Result<Measurement, ProfileError>,
) -> Result<Measurement, ProfileError> {
    m = reread::passed(ctx, m, mode, budget, &mut spent, &mut decide)?; // Issue #3558.
    if gated_target(&m.decision).is_none() {
        return Ok(m);
    }
    // A stub that built the measurement by hand kept no probes, so there is
    // nothing to judge or decide again on.
    let Some((live, mut probes)) = m.probed.clone() else {
        return Ok(m);
    };
    let ledger = ctx.rs.load_ledger()?;
    // #2211/#3181: target readings must follow departure and be no older
    // than the last swap or previous measurement. Revalidate races under lock.
    let (left, bound) = reread::departure(ledger.as_ref(), m.measured_at);
    let ledger = ledger.unwrap_or_default();
    let (damped, limits) = (ledger.swapped_away, ledger.model_limits);
    // Capped at `measured_at`: a live re-read made after the measurement
    // does not make this measurement's own target readings stale.
    let live_at = live_time(&live, m.measured_at);
    let week_max = ctx.settings.target_week_max;
    let mut lines = std::mem::take(&mut m.fresh_lines);
    let mut extra = m.seen.extra.clone();
    let mut done: Vec<ProfileName> = Vec::new();
    let mut not_tried = BTreeSet::new();
    let (mut attempts, mut rejected_unknown, mut unconfirmed) = (0, false, None);
    let max_handled = 2 * probes.len();
    let mut handled = 0;
    while let Some(to) = gated_target(&m.decision).cloned() {
        let Some(i) = probes.iter().position(|(n, _)| n == &to) else {
            break;
        };
        let left_at = left.as_ref().filter(|(f, _)| f == to.as_str()).map(|l| l.1);
        let damped_at = damped.get(to.as_str()).copied();
        let left_or_damped = damped_at.max(left_at); // #3663: #2820 ignores `bound`.
        let after = left_or_damped.max(bound);
        let t = (ctx.now)();
        let fresh = !stale(read_at(&probes[i].1, m.measured_at), live_at, after, t);
        if extra.confirmed.contains(&to) && fresh {
            break;
        }
        if handled >= max_handled {
            return Err(ProfileError::GateUnsettled);
        }
        handled += 1;
        // Reuse #2820 acceptance only while recovery is still eligible: due,
        // recent and with model weeks that allow it, as `Facts` requires.
        let sub = extra.substitute(&to, &probes[i].1);
        let at = reread::taken_at(&probes[i].1, m.measured_at, sub);
        let weeks = reread::unread_weeks(ctx, &m, &to, &probes[i].1, at, t, sub);
        let recent = reread::recent(at, left_or_damped, t);
        if (attempts > 0 || mode == Reread::Never || ctx.reread.is_none())
            && (!reread::due(&m) || !recent || !weeks.allow_unread() || done.contains(&to))
        {
            reread::stay_unconfirmed(ctx, &mut m);
            break;
        }
        let known = extra.unconfirmed.get(&to).copied();
        if let Some(why) = known
            && reread::due(&m)
            && weeks.allow_unread()
        {
            unconfirmed = Some((to, why));
            break;
        }
        let known_label = known.and_then(|u| u.label());
        // #3691: a read still running is joined or read again, not failed.
        let p_now = &probes[i].1;
        let failed_now = known_label.is_some()
            || (p_now.reading == Reading::Failed && !p_now.carried && !p_now.still_running);
        let mut read = None;
        if !failed_now && (done.contains(&to) || mode == Reread::Never || ctx.reread.is_none()) {
            // No hook or locked revalidation: never make another read.
            probes[i].1 = Probed::failed();
        } else {
            if !failed_now && ctx.stopping() {
                // `rotate stop`: make no read, which may take a probe
                // timeout, and no swap. The cycle sees the stop next.
                m.decision = Decision::Stay;
                break;
            }
            let remaining = budget.saturating_sub(spent());
            let age = at.map_or(0, |at| u64::try_from(t - at).unwrap_or(0));
            let facts = Facts {
                failed_now,
                attempts,
                can_read: !remaining.is_zero(),
                swap_due: reread::due(&m),
                model_full: weeks.full,
                model_known: weeks.known,
                label: known_label.or_else(|| extra.labels.get(&to).copied()),
                recent,
                above_live: weeks.above_live,
            };
            let step = if attempts > 0 && !failed_now {
                confirmation_spent(&facts)
            } else {
                next(&facts)
            };
            match step {
                // Issue #2820: no read, no line of its own, probe unchanged.
                Step::AcceptUnconfirmed(label) => {
                    let why = Unconfirmed::Unknown { label, age };
                    unconfirmed = Some(reread::accept(&mut extra, to, why));
                    break;
                }
                Step::AcceptStale(limit) => {
                    let why = Unconfirmed::NotTried { limit, age };
                    unconfirmed = Some(reread::accept(&mut extra, to, why));
                    break;
                }
                Step::Reject(why) => {
                    attempts += 1;
                    rejected_unknown |= matches!(why, Why::Unknown(_));
                    lines.push(reject(&to, &why, week_max));
                    extra.rejected.insert(to.clone());
                    // Unknown for the rest of the cycle, as the arms below make it.
                    probes[i].1 = Probed::failed();
                }
                Step::NotTried(Limit::Confirmation) => {
                    reread::stay_unconfirmed(ctx, &mut m);
                    break;
                }
                Step::NotTried(Limit::Count) => {
                    lines.push(fresh_msg::limit(&to));
                    not_tried.insert(to.clone());
                    extra.rejected.insert(to.clone());
                    probes[i].1 = Probed::failed();
                }
                Step::NotTried(Limit::Time) => {
                    // The gate's time budget is spent: unknown for this cycle.
                    lines.push(fresh_msg::time_limit(&to));
                    extra.labels.insert(to.clone(), ProbeLabel::Timeout);
                    extra.rejected.insert(to.clone());
                    probes[i].1 = Probed::failed();
                }
                Step::ReadAgain => {
                    attempts += 1;
                    let (p, label) = reread::join::read(ctx, &to, &probes[i].1, remaining);
                    let mut p = reread::fresh_probe(
                        ctx,
                        &to,
                        &probes[i].1,
                        p,
                        &m,
                        damped_at.is_some(),
                        &mut lines,
                    );
                    // Issue #3105: a read that says nothing, or is older than
                    // one held, is never swapped on; one with no label failed
                    // for a reason about the login (S2). #2820: see `after_unknown`.
                    let older = p.observed_at.and_then(|at| extra.older_by(&to, at));
                    let model_full = reread::model_rejects(ctx, &m, &to, &p);
                    let fresh = !stale(read_at(&p, m.measured_at), live_at, after, (ctx.now)());
                    if model_full {
                        lines.push(reject(&to, &Why::ModelWeek(ctx.settings.week_at), week_max));
                        extra.rejected.insert(to.clone());
                    } else if p == Probed::failed() || older.is_some() || !fresh {
                        let why = match (older, label) {
                            (Some(n), _) => Why::Older(n),
                            (None, Some(l)) => {
                                let step = reread::after_unknown(ctx, &m, &to, &p, at, l, facts);
                                if let Step::AcceptUnconfirmed(label) = step {
                                    let why = Unconfirmed::Unknown { label, age };
                                    unconfirmed = Some(reread::accept(&mut extra, to, why));
                                    break;
                                }
                                extra.labels.insert(to.clone(), l);
                                Why::Unknown(l)
                            }
                            (None, None) => Why::Unfit(Unfit::NoReading),
                        };
                        rejected_unknown |= matches!(why, Why::Unknown(_) | Why::Older(_));
                        let named = fresh_msg::named(&why, &limits, &probes[i]); // #3714
                        lines.push(reject(&to, &why, week_max) + &named);
                        extra.rejected.insert(to.clone());
                        p = Probed::failed();
                    } else {
                        extra.confirmed.insert(to.clone());
                        read = Some(p.clone());
                    }
                    probes[i].1 = p;
                }
            }
        }
        if !done.contains(&to) {
            done.push(to.clone());
        }
        let again = decide(live.clone(), probes.clone(), &extra, m.measured_at)?;
        debug_assert_eq!(
            again.failed, m.failed,
            "the gate counts the live probe once"
        );
        // A fresh reading that moved the decision off its target rejected it.
        if let Some(p) = read
            && gated_target(&again.decision) != Some(&to)
            && let Err(unfit) = fit(&Measured::new(to.clone(), &p), week_max)
        {
            lines.push(reject(&to, &Why::Unfit(unfit), week_max));
        }
        m = again;
    }
    // D10: a cycle left with nothing because every qualifying login's
    // reading was unknown or superseded is a stay with that note, not the
    // no-target line, whatever room the live login has (issue #3105).
    if m.decision == Decision::Alert && rejected_unknown {
        m.seen.why = Some(NoMove::after_rejection(m.seen.why.take()));
    }
    m.seen.extra = extra;
    m.seen.not_tried = not_tried;
    m.seen.unconfirmed = unconfirmed;
    m.fresh_lines = lines;
    Ok(m)
}
