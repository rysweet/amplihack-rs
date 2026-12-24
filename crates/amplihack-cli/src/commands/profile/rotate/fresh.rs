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
//! Issue #3728, point 12: an `overflow-in` move onto a credit login whose
//! reading is carried reads that login first (`fresh_credit.rs`).
//!
//! The gate writes nothing; its lines go to [`Measurement::fresh_lines`].

use super::cycle::Ctx;
use super::decide::target::{NoMove, Unfit, fit};
use super::decide::target_confirm::{
    Facts, Limit, Step, Unconfirmed, Why, confirmation_spent, next,
};
use super::decide::target_msg::{limited, reject};
use super::decide::target_seen::Extra;
use super::decide::{Decision, Measured, Probed, Reading};
use super::fresh_msg;
use super::measure::{self, ProbeLabel};
use super::observe::{Measurement, Snap, decide_with};
use crate::commands::profile::ProfileError;
use crate::commands::profile::name::ProfileName;
use std::time::{Duration, Instant};

/// Issue #3728, point 12: an `overflow-in` target read in the cycle.
#[path = "fresh_credit.rs"]
mod credit;
/// Issue #3734: its stale re-read still runs after a 429 (an open decision).
#[path = "live_fresh.rs"]
pub(in crate::commands::profile) mod live;
/// Issue #4026: a target's week for the host's models.
#[path = "fresh_model.rs"]
mod model;
/// The room a walk candidate's reading shows (`post::below`).
#[path = "fresh_post_reset.rs"]
pub(super) mod post;
#[path = "fresh_time.rs"]
mod time;
#[path = "fresh_unconfirmed.rs"]
mod unconfirmed;
pub(super) use credit::{gated, logins as credit_logins};
pub use model::{ModelReadFn, model_weeks_as_configured};
pub(super) use reread::due;
pub use time::{Reread, gated_target, live_time, made_read, read_at, stale};
/// Issue #3860: the confirming read of the plan login that regains first.
#[path = "fresh_regain.rs"]
pub(super) mod regain;
#[path = "fresh_reread.rs"]
mod reread;
#[cfg(test)]
pub(super) use reread::{configured_env, reread_env};
pub use reread::{reread_as_configured, reread_live_as_configured};

/// The oldest a target's reading may be. It equals the default passive
/// age (`DEFAULT_PASSIVE_MAX_AGE_SECS`) and the usage history's limit, so a
/// passive reading accepted by default is never too old on age alone.
pub const MAX_READING_AGE_SECS: i64 = 300;

/// Reads one candidate again, within the given deadline;
/// [`reread_as_configured`] outside tests. The deadline is what is left of the
/// gate's one time limit (see [`gate`]), never a fresh probe deadline per
/// read. Issue #2910: with the label of a read that said nothing.
pub type RereadFn = fn(&Ctx, &ProfileName, Duration) -> (Probed, Option<ProbeLabel>);

/// Confirms the chosen target once, including a fresh passive target, using the configured direct
/// reader. Issue #3848: while the live login can still run, a target is taken only on a read made
/// for this swap; a stored reading never stands in for one. A 429 or a failed read rejects the
/// target, and the next candidate is read (issue #4026). A live login that cannot run keeps the
/// #2820 move on the reading the decision used, when no candidate is confirmed, unless another
/// candidate's read answered in the cycle and that one's did not (`fresh_unconfirmed.rs`, issue
/// #3965). Locked revalidation reuses a read made in this cycle; it never reads another target.
/// The existing budget and stop handling apply. Ledger read failures remain errors; limit events
/// add no probe and the failed live count is unchanged.
pub fn gate(
    ctx: &Ctx,
    snap: &Snap,
    m: Measurement,
    mode: Reread,
) -> Result<Measurement, ProfileError> {
    let decision = m.decision.clone();
    let mut m = settle(
        ctx,
        snap,
        m,
        mode,
        measure::timeout_quiet(),
        |live, probes, extra, at| decide_with(ctx, snap, live, probes, at, extra),
    )?;
    m.fresh_lines.extend(limited(&m.seen, &decision));
    Ok(m)
}

/// The other logins' probes, by name.
type Probes = Vec<(ProfileName, Probed)>;

/// [`gate`] with the re-reads' total time limit and the decision passed in
/// ([`measure::timeout_quiet`] and [`decide_with`] outside tests), so a test
/// can check the cap and the time limit.
pub(super) fn settle(
    ctx: &Ctx,
    snap: &Snap,
    m: Measurement,
    mode: Reread,
    budget: Duration,
    decide: impl FnMut(Probed, Probes, &Extra, i64) -> Result<Measurement, ProfileError>,
) -> Result<Measurement, ProfileError> {
    let started = Instant::now();
    settle_timed(ctx, snap, m, mode, budget, || started.elapsed(), decide)
}

/// Issue #3778: a credit login of `snap` whose probe failed is never
/// confirmed here ([`gated`]); its entry call decides.
///
/// [`settle`] with the time spent so far passed in as `spent`, which `settle` answers from the
/// clock (issue #3008). The time limit is a rule about that figure alone: each read gets `budget`
/// less what is spent, and none is started once nothing is left. A test supplies a figure its
/// fake read advances, so it states the rule exactly and waits for nothing.
pub(super) fn settle_timed(
    ctx: &Ctx,
    snap: &Snap,
    mut m: Measurement,
    mode: Reread,
    budget: Duration,
    mut spent: impl FnMut() -> Duration,
    mut decide: impl FnMut(Probed, Probes, &Extra, i64) -> Result<Measurement, ProfileError>,
) -> Result<Measurement, ProfileError> {
    m = reread::passed(ctx, m, mode, budget, &mut spent, &mut decide)?; // Issue #3558.
    let live_now = credit::live(snap);
    m = credit::read(ctx, m, mode, budget, &mut spent, &mut decide)?; // #3728.
    let credit = credit::logins(snap);
    let live_credit = snap.measured_live().is_some_and(|n| credit.contains(n));
    if gated(&m, &credit).is_none() {
        credit::hold_unread(ctx, &mut m, &credit, live_now); // #3734
        return Ok(m);
    }
    // A stub that built the measurement by hand kept no probes, so there is
    // nothing to judge or decide again on.
    let Some((live, mut probes)) = m.probed.clone() else {
        return Ok(m);
    };
    // Issue #3965, part 3: the candidates whose read answered in this cycle:
    // the measurement, the walk and the reads made before the gate, then the
    // gate's own reads below.
    let key = snap.platform();
    let mut answered = unconfirmed::answered(&probes, key, m.measured_at);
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
    let how = (mode, budget);
    let mut done: Vec<ProfileName> = Vec::new();
    let mut rejected_unknown = false;
    // Issue #3848: whether a confirming read was made, and whether one answered, which spends the
    // decision's one confirmation. Issue #4026: one that failed, HTTP 429 included, does not, nor
    // does a rejection without a read, so the next candidate keeps its confirming read.
    let (mut confirmed_read, mut answered_read) = (false, false);
    let mut must_go = false;
    // Review finding 1 on #3962: off a live login left for the age of its
    // reading alone, no unconfirmed move onto a reading no newer than its
    // own. Not off one whose sign-in is ending (#3965, part 1).
    let aged = unconfirmed::aged(ctx, snap, &m, live_credit);
    let mut held_back = false;
    // The #2820 move kept for a live login that cannot run (#3848 ruling).
    let mut fallback = None;
    let max_handled = 2 * probes.len();
    let mut handled = 0;
    while let Some(to) = gated(&m, &credit).cloned() {
        let Some(i) = probes.iter().position(|(n, _)| n == &to) else {
            break;
        };
        let left_at = left.as_ref().filter(|(f, _)| f == to.as_str()).map(|l| l.1);
        let damped_at = damped.get(to.as_str()).copied();
        let left_or_damped = damped_at.max(left_at); // #3663: #2820 ignores `bound`.
        let after = left_or_damped.max(bound);
        let t = (ctx.now)();
        let fresh = !stale(read_at(&probes[i].1, m.measured_at), live_at, after, t);
        // Issue #3962: a live login left on its own 429 takes a target this
        // cycle has read on that read; no second one is made. One the cycle
        // has not read is read below. So does a live login that cannot run
        // once the confirming read is spent: each login is read once.
        let p_now = &probes[i].1;
        let leaving = unconfirmed::stuck(&m, live_credit, true);
        let read_now = (m.seen.live_exempt || (leaving && confirmed_read))
            && made_read(p_now, m.measured_at)
            && !reread::model_rejects(ctx, &m, &to, p_now);
        if fresh && (read_now || extra.confirmed.contains(&to)) {
            extra.confirmed.insert(to.clone());
            // Issue #4026: its week for the host's models, before it is taken.
            let left = budget.saturating_sub(spent());
            let state = (&mut probes[i].1, &mut extra, &mut lines);
            if credit.contains(&to) || !model::read(ctx, &m, &to, state, (mode, left)) {
                break;
            }
            // The next candidate, if the read moved the choice, keeps its confirming
            // read, unless `to` was taken for want of one (issue #4103).
            answered_read &= extra.confirmed_first;
            m = decide(live.clone(), probes.clone(), &extra, m.measured_at)?;
            let state = (&mut probes, &mut extra, &mut lines);
            m = credit::read_on(ctx, m, &live, state, how, &mut spent, &mut decide)?;
            continue;
        }
        // An earlier gate of this cycle took `to` unconfirmed (#2820).
        if let Some(why) = extra.unconfirmed.get(&to).copied()
            && unconfirmed::stuck(&m, live_credit, extra.refused())
        {
            m.seen.unconfirmed = Some((to, why));
            break;
        }
        let candidate = (&to, &probes[i].1);
        let before = unconfirmed::before(ctx, live_credit, (&m, &extra), candidate, left_or_damped);
        let before = unconfirmed::newer(before, aged, &mut held_back);
        if handled >= max_handled {
            return Err(ProfileError::GateUnsettled);
        }
        handled += 1;
        // Issue #3848: under the lock or with no reader, a target not already confirmed by a read
        // in this cycle is a stay. So is a target handled once already in this cycle and chosen
        // again: it is never read twice in a cycle, nor rejected twice.
        if mode == Reread::Never || ctx.reread.is_none() || done.contains(&to) {
            reread::stay_unconfirmed(ctx, &mut m);
            break;
        }
        // #3691: a read still running is joined or read again, not failed.
        let p_now = &probes[i].1;
        let failed_now = p_now.reading == Reading::Failed && !p_now.carried && !p_now.still_running;
        let mut read = None;
        if !failed_now && ctx.stopping() {
            // `rotate stop`: make no read, which may take a probe
            // timeout, and no swap. The cycle sees the stop next.
            m.decision = Decision::Stay;
            break;
        }
        let remaining = budget.saturating_sub(spent());
        let facts = Facts {
            failed_now,
            can_read: !remaining.is_zero(),
            label: extra.labels.get(&to).copied(),
        };
        // After a confirming read that answered, a target that would need a read is not read; one
        // whose probe failed is still rejected without a read, so a candidate confirmed in the
        // cycle is reached. Issue #3962: not off a live login that has to be left or cannot run.
        must_go |= leaving;
        let step = if answered_read && !failed_now && !must_go {
            confirmation_spent(&facts)
        } else {
            next(&facts)
        };
        match step {
            Step::Reject(why) => {
                if let Why::Unknown(label) = why {
                    let why = |age| Unconfirmed::Unknown { label, age };
                    unconfirmed::note(&mut fallback, before, why, Some(lines.len()));
                }
                rejected_unknown |= matches!(why, Why::Unknown(_));
                lines.push(reject(&to, &why, week_max));
                extra.rejected.insert(to.clone());
                // Unknown for the rest of the cycle, as the arms below make it.
                probes[i].1 = Probed::failed();
            }
            // Only while the live login can run: off one that cannot, the
            // reads go on (issue #3962), so no move is noted here. Issue
            // #4103: a confirmed login that still qualifies is taken.
            Step::NotTried(Limit::Confirmation) => {
                if reread::confirmed_first((&m, &to), &mut extra, &mut lines) {
                    m = decide(live.clone(), probes.clone(), &extra, m.measured_at)?;
                    if let Some(n) = gated(&m, &credit).filter(|n| extra.confirmed.contains(*n)) {
                        lines.push(fresh_msg::confirmed_first(n, &to));
                        continue;
                    }
                }
                reread::stay_unconfirmed(ctx, &mut m);
                break;
            }
            Step::NotTried(Limit::Time) => {
                // The gate's time budget is spent: unknown for this cycle.
                let why = |age| Unconfirmed::TimeLimit { age };
                unconfirmed::note(&mut fallback, before, why, Some(lines.len()));
                lines.push(fresh_msg::time_limit(&to));
                extra.labels.insert(to.clone(), ProbeLabel::Timeout);
                extra.rejected.insert(to.clone());
                probes[i].1 = Probed::failed();
            }
            Step::ReadAgain => {
                confirmed_read = true;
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
                answered_read |= p != Probed::failed();
                // A read that gave a reading answered, whatever it showed.
                if made_read(&p, m.measured_at) {
                    answered.insert(to.clone());
                }
                // Issue #3105: a read that says nothing, or is older than
                // one held, is never swapped on; one with no label failed
                // for a reason about the login (S2).
                let older = p.observed_at.and_then(|at| extra.older_by(&to, at));
                let model_full = reread::model_rejects(ctx, &m, &to, &p);
                let fresh = !stale(read_at(&p, m.measured_at), live_at, after, (ctx.now)());
                if model_full {
                    lines.push(reject(&to, &Why::ModelWeek(ctx.settings.week_at), week_max));
                    extra.rejected.insert(to.clone());
                } else if p == Probed::failed() || older.is_some() || !fresh {
                    let why = match (older, label) {
                        (Some(n), _) => Why::Older(n),
                        // Issue #3848: a 429 or a failed read is never
                        // replaced by the stored figure the decision used.
                        (None, Some(l)) => {
                            let why = |age| Unconfirmed::Unknown { label: l, age };
                            let at = Some(lines.len()); // The reject line below.
                            unconfirmed::note(&mut fallback, before, why, at);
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
        done.push(to.clone());
        if read.as_ref().is_some_and(|p| regain::kept(ctx, &m, &to, p)) {
            extra.regains_first = Some(to.clone()); // The first reads fixed the order.
        }
        // #3860: a target taken above the ceiling is not rejected for it.
        let ceiling = if m.seen.above_ceiling.as_ref() == Some(&to) {
            100
        } else {
            week_max
        };
        let again = decide(live.clone(), probes.clone(), &extra, m.measured_at)?;
        debug_assert_eq!(
            again.failed, m.failed,
            "the gate counts the live probe once"
        );
        // A fresh reading that moved the decision off its target rejected it.
        if let Some(p) = read
            && gated_target(&again.decision) != Some(&to)
            && let Err(unfit) = fit(&Measured::new(to.clone(), &p), ceiling)
        {
            lines.push(reject(&to, &Why::Unfit(unfit), week_max));
        }
        m = again;
        // Issue #3728, point 12: a credit login on a carried reading is read.
        let state = (&mut probes, &mut extra, &mut lines);
        m = credit::read_on(ctx, m, &live, state, how, &mut spent, &mut decide)?;
    }
    let aged_stay = held_back && fallback.is_none();
    // A credit login read by `credit::read_into` above answered too.
    answered.extend(unconfirmed::answered(&probes, key, m.measured_at));
    let fallback = unconfirmed::drop_blind(fallback, &answered);
    let gate = (&probes[..], &mut lines);
    let (mut m, extra) = unconfirmed::settle((m, extra), fallback, ctx.stopping(), gate);
    // D10: a cycle left with nothing because every qualifying login's
    // reading was unknown or superseded is a stay with that note, not the
    // no-target line, whatever room the live login has (issue #3105).
    if m.decision == Decision::Alert && rejected_unknown {
        m.seen.why = Some(NoMove::after_rejection(m.seen.why.take()));
    }
    m.seen.extra = extra;
    m.fresh_lines = lines;
    credit::hold_unread(ctx, &mut m, &credit, live_now); // #3734
    // Issue #3965, part 2: the stay line only when the gate ends with no move.
    if aged_stay && !matches!(m.decision, Decision::Swap { .. }) {
        let live = snap.measured_live().zip(aged);
        let line = live.map(|(n, at)| fresh_msg::aged_stay(n, m.measured_at - at));
        m.fresh_lines.extend(line);
    }
    Ok(m)
}
