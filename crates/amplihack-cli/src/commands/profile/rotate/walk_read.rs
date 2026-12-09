//! Issue #3728, point 7: fewer usage reads in a watch cycle, not slower
//! ones. A watch cycle, woken by `--interval` or by an event, reads the live
//! login, then the candidates one read at a time in candidate order, and
//! stops at the first candidate that is confirmed. Before, an interval cycle
//! read every login at once, so the number of reads in one cycle grew with
//! the number of logins and one cycle could meet the usage endpoint's rate
//! limit for most of them.
//!
//! The candidate order is the plan logins in name order, then the credit
//! logins by tier. A candidate is confirmed when:
//!
//! - its read in the cycle shows a plan login eligible as a target (within
//!   `--target-week-max`) and below `--session-at`, with no per-model week
//!   at or above `--week-at` (`fresh::post::below`); or
//! - its read in the cycle said nothing (an unknown read, such as HTTP 429),
//!   and the reading the watch kept of it shows that room and was taken after
//!   its windows' stated resets (`fresh::post::room`, issue #3728 point 5).
//!
//! At a confirmed candidate, or when no candidate is left, the cycle decides
//! on what it has. The walk ends when the decision is settled: a stay that
//! needs no target, or a move to a plan login. A decision that still needs a
//! target (an ALERT, a move onto credits, or a stay on credits) reads on,
//! from the next candidate. When the decision moves to a candidate whose
//! read failed, the swap is not due, and no test call was made on it in the
//! cycle, the walk makes one (`fresh::post::test_call`, point 6). An
//! accepted call settles the decision, and the freshness gate takes the
//! target on its last good reading. Any other answer leaves the candidate
//! out as a target for the rest of the cycle, and the cycle decides again.
//!
//! A candidate the walk did not reach is decided on the reading the watch
//! kept of it when that reading can still stand (`Stored::usable` with no
//! age limit: every window it reports resets after now, and its per-model
//! weeks were read under the login's account), marked `carried`, so the
//! freshness gate reads it before any swap to it. One with no such reading
//! is left out of the decision, and the `wake:` line counts it.
//!
//! As before, a candidate whose kept reading shows a week spent until a
//! stated reset is not read (issue #3716), and a cycle woken by an event
//! takes a candidate's figures from a kept reading taken within
//! `--interval` (issue #2909). No candidate is read twice in one cycle: the
//! gate's confirming read of a target read in the walk is not made, and the
//! gate reads only a target the walk did not read. No delay, interval,
//! timer, poll or retry is added. The one-shot `rotate` and `--dry-run` read
//! every login.

use super::super::super::decide::{Decision, Probed, Reading, Reason};
use super::super::super::fresh::{self, read_at};
use super::super::super::measure::{Gathered, Live};
use super::super::super::observe::{Measurement, Snap};
use super::super::super::overflow::Tag;
use super::super::Ctx;
use super::decide::{self, Cycle, Walked};
use super::{ReadFn, models_belong};
use crate::commands::profile::ProfileError;
use crate::commands::profile::name::ProfileName;
use std::collections::VecDeque;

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
/// read after the issue #3716 rule, and `spent` the kept readings it took in
/// their place.
pub(super) fn measure(
    ctx: &Ctx,
    snap: &Snap,
    read: ReadFn,
    live: Live<'_>,
    c: &Cycle<'_>,
    (to_read, spent): (Vec<ProfileName>, Vec<(ProfileName, Probed)>),
    unbound: &[ProfileName],
) -> Result<Measurement, ProfileError> {
    let at = c.at;
    let (queue, mut carried) = event_split(ctx, snap, order(snap, to_read), at);
    carried.extend(spent);
    let mut queue: VecDeque<ProfileName> = queue.into();
    let first: Vec<ProfileName> = queue.pop_front().into_iter().collect();
    let (probe, live_label, mut got, mut labels): Gathered =
        read(ctx, snap, live, &first, unbound, at);
    let mut walked = Walked::default();
    let mut decide_now = first.iter().any(|n| confirms(ctx, snap, n, &got, at));
    loop {
        if decide_now || queue.is_empty() {
            let (rest, unread) = rest(ctx, snap, &queue, at);
            walked.unread = unread;
            let stored = carried.iter().cloned().chain(rest).collect();
            let g = (probe.clone(), live_label, got.clone(), labels.clone());
            let mut m = decide::on(ctx, snap, c, g, stored, Some(&walked))?;
            let step = settle(ctx, &m, &mut walked);
            // The gate sees the answer of a call made after this decision.
            m.seen.extra.tested.extend(walked.tested.clone());
            match step {
                Settle::Done => return Ok(m),
                Settle::Again => continue,
                Settle::ReadOn if queue.is_empty() => return Ok(m),
                Settle::ReadOn => {}
            }
        }
        let Some(next) = queue.pop_front() else {
            continue;
        };
        let (_, _, g, l) = read(ctx, snap, Live::Done, std::slice::from_ref(&next), &[], at);
        got.extend(g);
        labels.extend(l);
        decide_now = confirms(ctx, snap, &next, &got, at);
    }
}

/// The candidate order: the plan logins as given (name order), then the
/// credit logins by tier, in the given order within a tier.
fn order(snap: &Snap, to_read: Vec<ProfileName>) -> Vec<ProfileName> {
    let overflow = snap.decision_overflow();
    let tier = |n: &ProfileName| overflow.iter().find(|e| &e.name == n).map(|e| e.tier);
    let (mut credit, plan): (Vec<_>, Vec<_>) = to_read.into_iter().partition(|n| tier(n).is_some());
    credit.sort_by_key(|n| tier(n));
    plan.into_iter().chain(credit).collect()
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
/// read shows room below the thresholds, or whose read said nothing while
/// its kept reading, taken after its windows' stated resets, shows that room.
fn confirms(
    ctx: &Ctx,
    snap: &Snap,
    name: &ProfileName,
    got: &[(ProfileName, Probed)],
    at: i64,
) -> bool {
    if snap.decision_overflow().iter().any(|e| &e.name == name) {
        return false;
    }
    let Some((_, p)) = got.iter().find(|(n, _)| n == name) else {
        return false;
    };
    if read_at(p, at).is_some() {
        return fresh::post::below(&ctx.settings, name, p);
    }
    p.unknown && fresh::post::room(ctx, name, at)
}

/// What the walk does after the decision `m`.
fn settle(ctx: &Ctx, m: &Measurement, walked: &mut Walked) -> Settle {
    match &m.decision {
        Decision::Swap {
            reason: Reason::OverflowIn,
            ..
        }
        | Decision::Alert => Settle::ReadOn,
        Decision::Stay if m.tag == Some(Tag::On) => Settle::ReadOn,
        Decision::Stay => Settle::Done,
        Decision::Swap { to, .. } => test_call(ctx, m, to, walked),
    }
}

/// Issue #3728, point 6: one test call on the target `to` of the decision
/// `m` when its read failed in the cycle and the swap is not due.
fn test_call(ctx: &Ctx, m: &Measurement, to: &ProfileName, walked: &mut Walked) -> Settle {
    let failed = m
        .probed
        .as_ref()
        .and_then(|(_, probes)| probes.iter().find(|(n, _)| n == to))
        .is_some_and(|(_, p)| p.reading == Reading::Failed && p.unknown);
    if !failed || fresh::due(m) || walked.tested.contains_key(to) {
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
