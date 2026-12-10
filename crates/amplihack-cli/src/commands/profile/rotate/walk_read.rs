//! Issue #3728, point 7: fewer usage reads in a watch cycle, not slower
//! ones. A watch cycle, woken by `--interval` or by an event, reads the live
//! login, then the candidates one read at a time in the order below, and
//! decides as soon as it has what the decision needs. Before, an interval
//! cycle read every login at once, so the number of reads in one cycle grew
//! with the number of logins and one cycle could meet the usage endpoint's
//! rate limit for most of them.
//!
//! The order is the one the decision ranks targets in, on the readings the
//! watch kept (`walk_order.rs`): plan logins whose windows have reset since,
//! then those with room, most room first, then those with no reading that
//! can stand, then those without room, then credit logins by tier.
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
//! the cycle, or a stay on a credit login at a threshold) reads on.
//!
//! A decision that turns on the credit logins also reads on while one is
//! left unread ([`waits_for_credit`]). The API key is never read: its
//! reading is the synthetic one (`Probed::platform`), which no read in the
//! cycle replaces, and a credit login with no reading that can stand is left
//! out of a settled decision. So, on the readings the walk has, the API key
//! can look like the only per-token target while a credit login, which comes
//! before it (#1700), was never asked. The walk therefore reads on from:
//!
//! - a move onto the API key, from any live login;
//! - with the API key live, a stay on it, or a move to a plan login the walk
//!   did not confirm (one at or above `--session-at`): off the API key a
//!   credit login below `--session-at` comes before such a plan login, and
//!   any credit login before a stay on the key.
//!
//! It reads the credit logins by tier, so a decision it ends on has read
//! every credit login ahead of the one it takes, and the API key only
//! after all of them. A walk that ends early is the exception below.
//!
//! When the decision moves to a plan login whose read failed, the swap is
//! not due, no test call was made on it in the cycle, and the reading the
//! watch kept of it after its windows' resets shows room, the walk makes
//! one test call on it (`fresh::post::test_call`, point 6), the condition
//! under which the freshness gate counts the answer. An accepted call
//! settles the decision, and the gate takes the target on its last good
//! reading. Any other answer leaves the candidate out as a target for the
//! rest of the cycle, and the cycle decides again.
//!
//! The walk reads no further candidate once a request answers HTTP 429 (the
//! endpoint is refusing reads, and one more read adds to its load), once the
//! cycle's one deadline has passed (`measure::cycle_deadline` from the
//! instant the walk began, shared by every read of the walk), or once a stop
//! is requested. It then decides on what it has, and the `wake:` line says
//! which of the three ended it (`wake_msg::Unread`), even when every
//! candidate left has a kept reading. A read the reader declined under the
//! login's own saved retry deadline sent no request
//! (`ProbeLabel::RetryHeld`): that deadline belongs to one login's token,
//! so the login is unknown and the walk goes on.
//!
//! A candidate the walk did not reach is decided on the reading the watch
//! kept of it when that reading can still stand (`Stored::usable` with no
//! age limit), marked `carried`. The freshness gate reads such a candidate
//! before any swap to it: a plan login as a target chosen by reading
//! (`fresh::gate`), and a credit login before an `overflow-in` move onto it
//! (`fresh_credit.rs`, point 12). That covers a move the walk returns after
//! it ended, and one the live step decides after the walk on the live
//! login's projected session.
//!
//! A candidate with no such reading, when the walk ended early for one of
//! the three reasons above, is decided on as unknown: a failed read with
//! the label of what ended the walk (`ProbeLabel::NotReadRefused`,
//! `NotReadDeadline`, `NotReadStop`), as a read still running at the
//! deadline was before the walk. So the rules that need every plan login
//! known apply to it: the API key is not taken (#3538) and the earliest
//! reset for `--overflow-wait` waits for it. A cycle that then finds no
//! target never writes `no profile has capacity` (D9): its no-target line
//! takes the `no capacity known` wording and counts such logins by that
//! label, and a line that names the plan logins holding an overflow login
//! back names each of them as not measured. That line is an ALERT, as it
//! was for a read still running at the deadline before the walk. The stay
//! of D10 (`fresh::gate`, `NoMove::after_rejection`) does not apply: it
//! turns an ALERT into a stay only when the gate rejected a chosen target
//! on an unknown reading, and here no target was chosen. The cycle line
//! names each such login with its label. A credit login left so is not a
//! target, as a credit login whose read failed is not (#1700), and as one
//! still being read at the deadline was not before the walk: an early end
//! can reach the API key with it unread, which a settled walk cannot. When
//! the walk ended because the decision was settled (a confirmed candidate,
//! or a decision that needed no credit login) such a candidate is left out
//! of the decision, which did not need it. Either way the `wake:` line
//! counts it with the reason the walk read no further.
//!
//! A cycle woken by an event takes a candidate's figures from a kept reading
//! taken within `--interval` (issue #2909), and does not read the logins
//! with no bound account; a cycle woken by `--interval` reads those in its
//! first read, for the token refresh it may make. No candidate is read
//! twice in one cycle: the gate's confirming read of a target read in the
//! walk is not made, and the gate reads only a target the walk did not
//! read. No delay, interval, timer, poll or retry is added. The one-shot
//! `rotate` and `--dry-run` read every login.

use super::super::super::decide::{Decision, Measured, Probed, Reading, Reason};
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
    let (queue, mut carried) =
        order::event_split(ctx, snap, order::order(ctx, snap, to_read, at), at);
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
    // Only a cycle woken by `--interval` reads the logins with no bound
    // account, for the token refresh the read may make (`event_read.rs`).
    let unbound = if ctx.event { &[] } else { unbound };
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
            walked.unread = unread.len();
            let settled = if confirmed {
                Unread::Confirmed
            } else {
                Unread::Settled
            };
            walked.why = (!queue.is_empty()).then_some(end.unwrap_or(settled));
            let stored = carried.iter().cloned().chain(rest).collect();
            let (mut probes, mut said) = (got.clone(), labels.clone());
            if let Some(label) = end.and_then(not_read) {
                probes.extend(unread.iter().map(|n| (n.clone(), Probed::failed())));
                said.extend(unread.into_iter().map(|n| (n, label)));
            }
            let g = (probe.clone(), live_label, probes, said);
            let mut m = decide::on(ctx, snap, c, g, stored, Some(&walked))?;
            let credit_left = queue.iter().any(is_credit);
            let step = if credit_left && waits_for_credit(snap, &m, confirmed) {
                Settle::ReadOn
            } else {
                settle(ctx, &m, &mut walked, deadline)
            };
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
/// A read declined under the login's own saved retry deadline sent no
/// request (`ProbeLabel::RetryHeld`): it says nothing new about the
/// endpoint, so the login is unknown and the walk goes on.
fn refusal(label: ProbeLabel) -> bool {
    matches!(label, ProbeLabel::Http429 | ProbeLabel::RetryNotSaved)
}

/// The label of a candidate the walk did not reach and has no kept reading
/// for, when the walk ended early for `why`; `None` when it ended because
/// the decision was settled, which did not need the candidate.
fn not_read(why: Unread) -> Option<ProbeLabel> {
    match why {
        Unread::Refused => Some(ProbeLabel::NotReadRefused),
        Unread::Deadline => Some(ProbeLabel::NotReadDeadline),
        Unread::Stop => Some(ProbeLabel::NotReadStop),
        Unread::Confirmed | Unread::Settled => None,
    }
}

/// The kept readings that stand for the candidates the walk did not reach,
/// and the candidates that have none.
fn rest(
    ctx: &Ctx,
    snap: &Snap,
    queue: &VecDeque<ProfileName>,
    at: i64,
) -> (Vec<(ProfileName, Probed)>, Vec<ProfileName>) {
    let (mut kept, mut unread) = (Vec::new(), Vec::new());
    for name in queue {
        match ctx.stored.usable(name, at, i64::MAX) {
            Some(p) if models_belong(ctx, snap, name, &p) => kept.push((name.clone(), p)),
            _ => unread.push(name.clone()),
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

/// Whether the decision `m` turns on the credit logins the walk has not
/// read (module documentation): a move onto the API key; and, with the API
/// key live, a stay or an ALERT, or a move to a plan login when the last
/// candidate read was not `confirmed`. A move onto a credit login is
/// [`settle`]'s to judge, as is any decision off another live login.
fn waits_for_credit(snap: &Snap, m: &Measurement, confirmed: bool) -> bool {
    let key = snap.platform();
    let credit = |n: &ProfileName| snap.decision_overflow().iter().any(|e| &e.name == n);
    match &m.decision {
        Decision::Swap { to, .. } if key == Some(to) => true,
        Decision::Swap { to, .. } => snap.platform_live() && !confirmed && !credit(to),
        Decision::Stay | Decision::Alert => snap.platform_live(),
    }
}

/// What the walk does after the decision `m`, with `deadline` the cycle's
/// one deadline.
fn settle(ctx: &Ctx, m: &Measurement, walked: &mut Walked, deadline: Instant) -> Settle {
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
        Decision::Stay if m.tag == Some(Tag::On) && m.seen.leave_due() => Settle::ReadOn,
        Decision::Stay => Settle::Done,
        Decision::Swap { to, .. } => test_call(ctx, m, to, walked, deadline),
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
/// step, so none is made. No call is started after a stop request or once
/// the cycle's `deadline` has passed ([`call_time`]): the decision then
/// stands, and the freshness gate decides on the target within its own
/// time limit, as for any target. A call that is started is given what is
/// left before the deadline (`CallCheckFn`'s timeout), so it ends by then.
fn test_call(
    ctx: &Ctx,
    m: &Measurement,
    to: &ProfileName,
    walked: &mut Walked,
    deadline: Instant,
) -> Settle {
    let failed = probe_of(m, to).is_some_and(|p| p.reading == Reading::Failed && p.unknown);
    let post = fresh::post::room(ctx, to, m.measured_at);
    if !failed || !post || fresh::due(m) || walked.tested.contains_key(to) {
        return Settle::Done;
    }
    let Some(left) = call_time(ctx, deadline, Instant::now()) else {
        return Settle::Done;
    };
    if fresh::post::test_call(ctx, to, &mut walked.tested, left) {
        return Settle::Done;
    }
    if walked.tested.contains_key(to) {
        walked.rejected.insert(to.clone());
        return Settle::Again;
    }
    Settle::Done
}

/// The time the walk may give a test call at `now`: what is left before the
/// cycle's `deadline`, the probe timeout at most; `None` after a stop
/// request or once the deadline has passed.
fn call_time(ctx: &Ctx, deadline: Instant, now: Instant) -> Option<Duration> {
    let left = deadline.saturating_duration_since(now);
    let quiet = super::super::super::measure::timeout_quiet();
    (!ctx.stopping() && !left.is_zero()).then(|| left.min(quiet))
}

/// The order the walk reads the candidates in.
#[path = "walk_order.rs"]
mod order;

#[cfg(test)]
#[path = "tests_issue_3728_walk.rs"]
mod tests;
