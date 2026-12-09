//! Issue #3728, point 7: fewer usage reads in a watch cycle, not slower
//! ones. A watch cycle, woken by `--interval` or by an event, reads the live
//! login, then the candidates one read at a time in the order below, and
//! decides as soon as it has what the decision needs. Before, an interval
//! cycle read every login at once, so the number of reads in one cycle grew
//! with the number of logins and one cycle could meet the usage endpoint's
//! rate limit for most of them.
//!
//! The order ([`order`]) is the one the decision ranks targets in, on the
//! readings the watch kept (`Stored`):
//!
//! 1. plan logins whose kept reading states a window, per-model weeks
//!    included, that has reset since, in name order: their use has started
//!    again, so they are read first;
//! 2. plan logins whose kept reading still stands (`Stored::usable`, kept
//!    under the login's account) and shows room below the lines
//!    (`fresh::post::below`), most room first by the one ranking
//!    (`target::ranked`), name order breaking ties;
//! 3. plan logins with no such reading (never read by this watch, every read
//!    failed, or logged in again under another account), then those whose
//!    kept reading stands without room below the lines, in name order;
//! 4. credit logins by tier.
//!
//! A plan login whose kept reading shows its session at or above
//! `--session-at`, or a week spent, until a stated reset is not read at all
//! (`spent_read`): until that reset no read can show it below the lines.
//!
//! Within one window use only rises, so the first candidate of (2) whose
//! read shows room is the one a cycle that read every login would rank
//! first, unless a login of (3) has more, or a login's room fell below
//! another's since its kept reading. A login the watch has never read is
//! read only when the walk reaches it, so a watch that has just started
//! takes the first login with room in name order, and `--dry-run`, which
//! reads every login, can name another target in that case.
//!
//! A candidate is confirmed when:
//!
//! - its read in the cycle shows a plan login eligible as a target (within
//!   `--target-week-max`) and below `--session-at`, with no per-model week
//!   at or above `--week-at` (`fresh::post::below`); or
//! - its read in the cycle said nothing (an unknown read, such as HTTP 429),
//!   and the reading the watch kept of it shows that room and was taken after
//!   its windows' stated resets (`fresh::post::room`, issue #3728 point 5);
//!   or
//! - it is a credit login, read in the cycle, that takes the work below
//!   `--session-at` (`overflow::credit::{takes, below}`, point 12).
//!
//! The cycle decides at a confirmed candidate, after the last plan login it
//! reads and before the first credit login, and when it reads no more. The
//! walk ends when the decision is settled: a stay that needs no target (a
//! stay on a credit login below its thresholds included), a move to a plan
//! login, or a move onto a credit login read in the cycle. A decision that
//! still needs a target (an ALERT, a move onto a credit login not read in
//! the cycle, or a stay on a credit login at a threshold) reads on. When the
//! decision moves to a plan login whose read failed, the swap is not due, no
//! test call was made on it in the cycle, and the reading the watch kept of
//! it after its windows' resets shows room, the walk makes one test call on
//! it (`fresh::post::test_call`, point 6), the condition under which the
//! freshness gate counts the answer. An accepted call settles the decision,
//! and the gate takes the target on its last good reading. Any other answer
//! leaves the candidate out as a target for the rest of the cycle, and the
//! cycle decides again.
//!
//! The walk reads no further candidate once a read answers HTTP 429 (the
//! endpoint is refusing reads, and one more read adds to its load), once the
//! cycle's one deadline has passed (`measure::cycle_deadline` from the
//! instant the walk began, shared by every read of the walk), or once a stop
//! is requested. It then decides on what it has, and the `wake:` line says
//! which of the three ended it (`wake_msg::Unread`), even when every
//! candidate left has a kept reading.
//!
//! A candidate the walk did not reach is decided on the reading the watch
//! kept of it when that reading can still stand (`Stored::usable` with no
//! age limit), marked `carried`. The freshness gate reads such a candidate
//! before any swap to it: a plan login as a target chosen by reading
//! (`fresh::gate`), and a credit login before an `overflow-in` move onto it
//! (`fresh_credit.rs`, point 12). That covers a move the walk returns after
//! it ended, and one the live step decides after the walk on the live
//! login's projected session. A candidate with no such reading is left out
//! of the decision, and the `wake:` line counts it with the reason the walk
//! read no further: a confirmed candidate, a decision that needed no credit
//! login, or one of the three above.
//!
//! A cycle woken by an event takes a candidate's figures from a kept reading
//! taken within `--interval` (issue #2909). No candidate is read twice in
//! one cycle: the gate's confirming read of a target read in the walk is not
//! made, and the gate reads only a target the walk did not read. No delay,
//! interval, timer, poll or retry is added. The one-shot `rotate` and
//! `--dry-run` read every login.

use super::super::super::decide::{Decision, Measured, Probed, Reading, Reason, target};
use super::super::super::fresh::{self, read_at};
use super::super::super::log::wake_msg::Unread;
use super::super::super::measure::{Gathered, Live, ProbeLabel, cycle_deadline};
use super::super::super::observe::{Measurement, Snap};
use super::super::super::overflow::{Tag, credit};
use super::super::Ctx;
use super::decide::{self, Cycle, Walked};
use super::{ReadFn, models_belong};
use crate::commands::profile::ProfileError;
use crate::commands::profile::name::ProfileName;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// What the walk does after a decision.
enum Settle {
    /// The decision stands.
    Done,
    /// A test call was not accepted: decide again without the candidate.
    Again,
    /// The decision still needs a target: read the next candidate.
    ReadOn,
}

/// A watch cycle's reads and decision. `to_read` are the candidates left to
/// read after the `spent_read` rule, and `spent` the kept readings it took
/// in their place.
pub(super) fn measure(
    ctx: &Ctx,
    snap: &Snap,
    read: ReadFn,
    live: Live<'_>,
    c: &Cycle<'_>,
    (to_read, spent): (Vec<ProfileName>, Vec<(ProfileName, Probed)>),
    unbound: &[ProfileName],
) -> Result<Measurement, ProfileError> {
    let (at, start) = (c.at, Instant::now());
    let deadline = cycle_deadline(start, Duration::from_secs(ctx.settings.interval));
    let (queue, mut carried) = event_split(ctx, snap, order(ctx, snap, to_read, at), at);
    carried.extend(spent);
    let mut queue: VecDeque<ProfileName> = queue.into();
    let is_credit = |n: &ProfileName| snap.decision_overflow().iter().any(|e| &e.name == n);
    let first: Vec<ProfileName> = queue
        .front()
        .filter(|n| !is_credit(n))
        .cloned()
        .into_iter()
        .collect();
    queue.drain(..first.len());
    let (probe, live_label, mut got, mut labels): Gathered =
        read(ctx, snap, live, (&first, unbound), at, start);
    let mut refused = live_label.is_some_and(refusal) || labels.iter().any(|(_, l)| refusal(*l));
    let mut walked = Walked::default();
    let plan_done = |queue: &VecDeque<ProfileName>| queue.front().is_none_or(is_credit);
    let mut confirmed = first.iter().any(|n| confirms(ctx, snap, n, &got, at));
    let mut decide_now = confirmed || plan_done(&queue);
    loop {
        let end = end(ctx, refused, deadline);
        let ended = end.is_some() || queue.is_empty();
        if decide_now || ended {
            let (rest, unread) = rest(ctx, snap, &queue, at);
            walked.unread = unread;
            let settled = if confirmed {
                Unread::Confirmed
            } else {
                Unread::Settled
            };
            walked.why = (!queue.is_empty()).then_some(end.unwrap_or(settled));
            let stored = carried.iter().cloned().chain(rest).collect();
            let g = (probe.clone(), live_label, got.clone(), labels.clone());
            let mut m = decide::on(ctx, snap, c, g, stored, Some(&walked))?;
            let step = settle(ctx, &m, &mut walked);
            // The gate sees the answer of a call made after this decision.
            m.seen.extra.tested.extend(walked.tested.clone());
            match step {
                Settle::Done => return Ok(m),
                Settle::Again => continue,
                Settle::ReadOn if ended => return Ok(m),
                Settle::ReadOn => {}
            }
        }
        let Some(next) = queue.pop_front() else {
            continue;
        };
        let (_, _, g, l) = read(
            ctx,
            snap,
            Live::Done,
            (std::slice::from_ref(&next), &[]),
            at,
            start,
        );
        refused |= l.iter().any(|(_, l)| refusal(*l));
        got.extend(g);
        labels.extend(l);
        confirmed = confirms(ctx, snap, &next, &got, at);
        decide_now = confirmed || (!is_credit(&next) && plan_done(&queue));
    }
}

/// Why the walk can read no further candidate: a read the endpoint refused,
/// the cycle's deadline, or a stop request, in that order.
fn end(ctx: &Ctx, refused: bool, deadline: Instant) -> Option<Unread> {
    if refused {
        Some(Unread::Refused)
    } else if Instant::now() >= deadline {
        Some(Unread::Deadline)
    } else {
        ctx.stopping().then_some(Unread::Stop)
    }
}

/// Whether a read's label says the usage endpoint refused it (HTTP 429).
fn refusal(label: ProbeLabel) -> bool {
    matches!(label, ProbeLabel::Http429 | ProbeLabel::RetryNotSaved)
}

/// The candidate order of the module documentation, from the readings the
/// watch kept at `at`.
fn order(ctx: &Ctx, snap: &Snap, to_read: Vec<ProfileName>, at: i64) -> Vec<ProfileName> {
    let overflow = snap.decision_overflow();
    let tier = |n: &ProfileName| overflow.iter().find(|e| &e.name == n).map(|e| e.tier);
    let (mut credit, mut plan): (Vec<_>, Vec<_>) =
        to_read.into_iter().partition(|n| tier(n).is_some());
    credit.sort_by_key(|n| tier(n));
    plan.sort();
    let s = &ctx.settings;
    let (mut reset, mut room, mut unknown, mut without) = (vec![], vec![], vec![], vec![]);
    for name in plan {
        let same = snap.measured_account(&name).is_some_and(|a| {
            let kept = ctx.stored.accounts.get(&name);
            kept.is_some_and(|old| old.same(a))
        });
        let kept = ctx.stored.kept(&name).filter(|_| same);
        if kept.is_some_and(|(_, p)| reset_since(p, at)) {
            reset.push(name);
            continue;
        }
        let standing = kept.and_then(|_| ctx.stored.usable(&name, at, i64::MAX));
        match standing.filter(|p| models_belong(ctx, snap, &name, p)) {
            Some(p) if fresh::post::below(s, &name, &p) => room.push(Measured::new(name, &p)),
            Some(_) => without.push(name),
            None => unknown.push(name),
        }
    }
    let ranked = target::ranked(s, &room, 0)
        .into_iter()
        .map(|(n, _)| n.clone());
    let ranked: Vec<ProfileName> = ranked.collect();
    reset
        .into_iter()
        .chain(ranked)
        .chain(unknown)
        .chain(without)
        .chain(credit)
        .collect()
}

/// Whether the kept reading `p` states a session, all-models or per-model
/// week window that has reset by `at`.
fn reset_since(p: &Probed, at: i64) -> bool {
    let w = &p.windows;
    let passed = |r: Option<i64>| r.is_some_and(|r| r <= at);
    let windows = [&w.session, &w.week].into_iter().flatten();
    windows.into_iter().any(|w| passed(w.resets_at))
        || w.week_models.iter().any(|m| passed(m.resets_at))
}

/// In a cycle woken by an event, the candidates of `order` whose kept
/// reading stands within `--interval` are taken from it (issue #2909); the
/// others are read. In order, each part.
fn event_split(
    ctx: &Ctx,
    snap: &Snap,
    order: Vec<ProfileName>,
    at: i64,
) -> (Vec<ProfileName>, Vec<(ProfileName, Probed)>) {
    if !ctx.event {
        return (order, Vec::new());
    }
    let max_age = i64::try_from(ctx.settings.interval).unwrap_or(i64::MAX);
    let (mut to_read, mut stored) = ctx.stored.split(&order, at, max_age);
    stored.retain(|(name, p)| {
        let same = models_belong(ctx, snap, name, p);
        if !same {
            to_read.push(name.clone());
        }
        same
    });
    let to_read = order.into_iter().filter(|n| to_read.contains(n)).collect();
    (to_read, stored)
}

/// The kept readings that stand for the candidates the walk did not reach,
/// and how many of them have none.
fn rest(
    ctx: &Ctx,
    snap: &Snap,
    queue: &VecDeque<ProfileName>,
    at: i64,
) -> (Vec<(ProfileName, Probed)>, usize) {
    let mut unread = 0;
    let mut kept = Vec::new();
    for name in queue {
        match ctx.stored.usable(name, at, i64::MAX) {
            Some(p) if models_belong(ctx, snap, name, &p) => kept.push((name.clone(), p)),
            _ => unread += 1,
        }
    }
    (kept, unread)
}

/// Whether the candidate `name`, just read, is confirmed: a plan login whose
/// read shows room below the lines, or whose read said nothing while its
/// kept reading, taken after its windows' stated resets, shows that room; or
/// a credit login whose read shows it takes the work below `--session-at`.
fn confirms(
    ctx: &Ctx,
    snap: &Snap,
    name: &ProfileName,
    got: &[(ProfileName, Probed)],
    at: i64,
) -> bool {
    let Some((_, p)) = got.iter().find(|(n, _)| n == name) else {
        return false;
    };
    let s = &ctx.settings;
    if snap.decision_overflow().iter().any(|e| &e.name == name) {
        let m = Measured::new(name.clone(), p);
        return read_at(p, at).is_some() && credit::takes(s, &m) && credit::below(s, &m);
    }
    if read_at(p, at).is_some() {
        return fresh::post::below(s, name, p);
    }
    p.unknown && fresh::post::room(ctx, name, at)
}

/// What the walk does after the decision `m`.
fn settle(ctx: &Ctx, m: &Measurement, walked: &mut Walked) -> Settle {
    match &m.decision {
        Decision::Swap {
            reason: Reason::OverflowIn,
            to,
        } if read_now(m, to) => Settle::Done,
        Decision::Swap {
            reason: Reason::OverflowIn,
            ..
        }
        | Decision::Alert => Settle::ReadOn,
        Decision::Stay if m.tag == Some(Tag::On) && m.seen.live_spent => Settle::ReadOn,
        Decision::Stay => Settle::Done,
        Decision::Swap { to, .. } => test_call(ctx, m, to, walked),
    }
}

/// The probe the decision `m` had for `to`.
fn probe_of<'a>(m: &'a Measurement, to: &ProfileName) -> Option<&'a Probed> {
    let (_, probes) = m.probed.as_ref()?;
    probes.iter().find(|(n, _)| n == to).map(|(_, p)| p)
}

/// Whether `to` was read in the cycle of `m`.
fn read_now(m: &Measurement, to: &ProfileName) -> bool {
    probe_of(m, to).is_some_and(|p| read_at(p, m.measured_at).is_some())
}

/// Issue #3728, point 6: one test call on the target `to` of the decision
/// `m` when its read failed in the cycle, the swap is not due, and the
/// reading the watch kept of it after its windows' resets shows room
/// (`fresh::post::room`): the condition under which the gate counts an
/// accepted call. Without that reading a call could not change the gate's
/// step, so none is made.
fn test_call(ctx: &Ctx, m: &Measurement, to: &ProfileName, walked: &mut Walked) -> Settle {
    let failed = probe_of(m, to).is_some_and(|p| p.reading == Reading::Failed && p.unknown);
    let post = fresh::post::room(ctx, to, m.measured_at);
    if !failed || !post || fresh::due(m) || walked.tested.contains_key(to) {
        return Settle::Done;
    }
    let left = super::super::super::measure::timeout_quiet();
    if fresh::post::test_call(ctx, to, &mut walked.tested, left) {
        return Settle::Done;
    }
    if walked.tested.contains_key(to) {
        walked.rejected.insert(to.clone());
        return Settle::Again;
    }
    Settle::Done
}

#[cfg(test)]
#[path = "tests_issue_3728_walk.rs"]
mod tests;
