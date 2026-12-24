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
//! - it is a credit login, read in the cycle, that takes the work below
//!   `--session-at` (`overflow::credit::{takes, below}`, point 12).
//!
//! Issue #4034: on the credit fallback a plan login is confirmed only when
//! the host would leave the fallback for it (`fallback_last::takes`), so the
//! walk does not stop before a login it would take.
//!
//! The cycle decides at a confirmed candidate, after the last plan login it
//! reads and before the first credit login, and when it reads no more. The
//! walk ends when the decision is settled: a stay that needs no target (a
//! stay on a credit login below its thresholds included), a move to a plan
//! login, or a move onto a credit login read in the cycle. A decision that
//! still needs a target (an ALERT, a move onto a credit login not read in
//! the cycle, or a stay on a credit login at a threshold) reads on.
//!
//! Issue #1906: once a decision shows the swap due (`walk_due.rs`), the
//! walk no longer stops at a confirmed candidate. It reads every plan login
//! left, each once, and decides when none is left, by the one ranking among
//! those with the room the swap needs; its `wake:` line says how many it
//! read and why the target won. Before, a due swap took the first confirmed
//! candidate in the order below, even one nearly spent, while logins with
//! room were never read.
//!
//! It does not read again a plan login whose kept reading already shows no
//! session room a read could change (`walk_due::kept_no_room`), with one
//! exception a cycle: issue #4031, the first batch also reads the login with
//! the oldest kept reading of those left unread, or a login that a recorded
//! limit on one model keeps out is read by its `/usage` text
//! (`walk_recheck.rs`).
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
//! Issue #3885: also from an ALERT that a credit login's reading may turn
//! into a move above `--target-week-max` (`Seen::credit_wait`). It reads
//! the credit logins by tier, so a decision it ends on has read every credit
//! login ahead of the one it takes, and the API key only after all of them.
//! A walk that ends early is the exception below.
//!
//! Issue #3848: a plan login whose read in the cycle failed is never
//! confirmed, whatever the reading the watch kept of it shows, and the walk
//! makes no test call on it. The freshness gate rejects such a target
//! without a read, so neither could let the cycle swap to it. Before, the
//! walk stopped at such a login when its kept reading was taken after its
//! windows' resets (issue #3728, point 5), and made one test call on it as
//! a move target (point 6): a call on a login that had just failed its read,
//! whose answer the gate no longer used, and an accepted call ended the walk
//! while a refused one let it go on.
//!
//! The walk reads no further candidate once the cycle's one deadline has
//! passed (`measure::cycle_deadline` from the instant the walk began, shared
//! by every read of the walk), or once a stop is requested. It then decides
//! on what it has, and the `wake:` line says which of them ended it
//! (`wake_msg::Unread`), even when every candidate left has a kept reading.
//! Issue #3962: when the live login's own read answers HTTP 429 and it may
//! stay on what is known of it (`walk_due::stays_on_429`), the walk reads no
//! candidate after the first, and the `wake:` line says so: no candidate's
//! reading can change that stay. Otherwise a read that answers HTTP 429 does
//! not end the walk. The 429
//! and the retry deadline it saves belong to that login's token; the other
//! logins' reads answered while one login was refused (#3734's data), so
//! the walk goes on. That login is unknown for the cycle and is not read
//! again in it. A read the reader declined under the login's own saved retry
//! deadline sent no request (`ProbeLabel::RetryHeld`), and the walk goes on
//! as well.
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
//! the reasons above, is decided on as unknown: a failed read with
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
//! names each such login with its label. Issue #3778: a credit login left
//! so stays a target, as a credit login whose read failed does, and the
//! entry call decides, before the API key is tried. When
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

use super::super::super::decide::{Decision, Measured, Probed, Reason};
use super::super::super::fresh::{self, made_read};
use super::super::super::log::wake_msg::Unread;
use super::super::super::measure::{Gathered, Live};
use super::super::super::observe::affinity::fallback_last;
use super::super::super::observe::{Measurement, Snap};
use super::super::super::overflow::{Tag, credit};
use super::super::Ctx;
use super::decide::{self, Cycle, Walked};
use super::{ReadFn, models_belong};
use crate::commands::profile::ProfileError;
use crate::commands::profile::name::ProfileName;
use std::collections::VecDeque;
use std::time::Instant;

/// What the walk does after a decision.
enum Settle {
    /// The decision stands.
    Done,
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
    mut c: Cycle<'_>,
    (mut to_read, mut spent): (Vec<ProfileName>, Vec<(ProfileName, Probed)>),
    unbound: &[ProfileName],
) -> Result<Measurement, ProfileError> {
    let (at, start) = (c.at, Instant::now());
    let deadline = ctx.cycle_deadline(start);
    let picked = recheck::pick(ctx, snap, &mut to_read, &mut spent, at); // #4031
    let walk = order::order(ctx, snap, to_read, at, &c.live_elsewhere); // #3157
    let (queue, mut carried) = order::event_split(ctx, snap, walk, at);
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
    let batch = first.iter().chain(picked.iter().filter_map(|p| p.direct()));
    let batch: Vec<ProfileName> = batch.cloned().collect();
    let reads = || read(ctx, snap, live, (&batch, unbound), at, start);
    let (probe, live_label, mut got, mut labels): Gathered =
        recheck::once(ctx, picked.as_ref(), reads);
    let rechecked = recheck::settle(&mut c, picked, &mut got, &mut labels, &mut carried);
    recheck::run_text(ctx, &mut c, deadline);
    // Issue #3962: no candidate's reading can end this stay.
    let mut stays = due::stays_on_429(ctx, snap, &probe, live_label, at);
    let mut walked = Walked::default();
    let plan_done = |queue: &VecDeque<ProfileName>| queue.front().is_none_or(is_credit);
    let mut confirmed = first.iter().any(|n| confirms(ctx, snap, n, &got, at));
    let mut decide_now = confirmed || plan_done(&queue);
    // Issue #1906: once a decision finds the swap due, the walk reads every
    // plan login left before it decides again.
    let plan = first.iter().chain(&rechecked).chain(&queue);
    let plan: Vec<ProfileName> = due::plan(plan, is_credit);
    let mut due = false;
    // The guard's bound on the last due decision; logins left unread by it.
    let (mut bound, mut kept_no_room) = (None, 0);
    loop {
        let end = end(ctx, stays, deadline);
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
            let m = decide::on(ctx, snap, &c, g, stored, Some(&walked))?;
            let credit_left = queue.iter().any(is_credit);
            due |= due::is_due(ctx, snap, &m);
            if stays && due {
                // A limit event: the live login has to be left, so the
                // walk reads on as for any due swap.
                stays = false;
                continue;
            }
            bound = due.then(|| due::bound(ctx, snap, &m)).flatten();
            let read_on = due && end.is_none() && !plan_done(&queue);
            let step = if read_on || credit_left && waits_for_credit(snap, &m, confirmed) {
                Settle::ReadOn
            } else {
                settle(&m)
            };
            let finish = |mut m| {
                due::finish(ctx, snap, &mut m, (due, &plan, &got, kept_no_room));
                Ok(m)
            };
            match step {
                Settle::Done => return finish(m),
                Settle::ReadOn if ended => return finish(m),
                Settle::ReadOn => {}
            }
        }
        let Some(next) = queue.pop_front() else {
            continue;
        };
        let belongs = |p: &Probed| models_belong(ctx, snap, &next, p);
        let b = bound.filter(|_| !is_credit(&next));
        if let Some(p) = b.and_then(|b| due::kept_no_room(ctx, &next, at, b, belongs)) {
            (confirmed, decide_now) = (false, plan_done(&queue));
            carried.push((next, p));
            kept_no_room += 1;
            continue;
        }
        let one: (&[ProfileName], &[ProfileName]) = (std::slice::from_ref(&next), &[]);
        let (_, _, g, l) = read(ctx, snap, Live::Done, one, at, start);
        got.extend(g);
        labels.extend(l);
        confirmed = confirms(ctx, snap, &next, &got, at);
        decide_now = (confirmed && !due) || (!is_credit(&next) && plan_done(&queue));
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
/// read shows room below the lines, or a credit login whose read shows it
/// takes the work below `--session-at`. A read that said nothing confirms
/// nothing (issue #3848), and nor does a stored reading the read was served
/// (passive or cached, [`made_read`]).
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
        return made_read(p, at) && credit::takes(s, &m) && credit::below(s, &m);
    }
    let on_fallback = snap
        .measured_live()
        .is_some_and(|n| s.credit_fallback.is(n));
    let takes = || fallback_last::takes(s, &Measured::new(name.clone(), p));
    made_read(p, at) && fresh::post::below(s, name, p) && (!on_fallback || takes())
}

/// Whether the decision `m` turns on the credit logins the walk has not
/// read (module documentation): a move onto the API key; and, with the API
/// key live, a stay or an ALERT, or a move to a plan login when the last
/// candidate read was not `confirmed`; and `Seen::credit_wait` (#3885). A move
/// onto a credit login is [`settle`]'s to judge, as is any other decision.
fn waits_for_credit(snap: &Snap, m: &Measurement, confirmed: bool) -> bool {
    let key = snap.platform();
    let credit = |n: &ProfileName| snap.decision_overflow().iter().any(|e| &e.name == n);
    match &m.decision {
        _ if m.seen.credit_wait => true,
        Decision::Swap { to, .. } if key == Some(to) => true,
        Decision::Swap { to, .. } => snap.platform_live() && !confirmed && !credit(to),
        Decision::Stay | Decision::Alert => snap.platform_live(),
    }
}

/// What the walk does after the decision `m`. A move to a plan login
/// settles it: the freshness gate decides on the target, and rejects one
/// whose read in the cycle failed without a read (issue #3848).
fn settle(m: &Measurement) -> Settle {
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
        Decision::Stay | Decision::Swap { .. } => Settle::Done,
    }
}

/// The probe the decision `m` had for `to`.
fn probe_of<'a>(m: &'a Measurement, to: &ProfileName) -> Option<&'a Probed> {
    let (_, probes) = m.probed.as_ref()?;
    probes.iter().find(|(n, _)| n == to).map(|(_, p)| p)
}

/// Whether `to` was read in the cycle of `m` by a read made, not served a
/// passive or cached reading ([`made_read`], issue #3848).
fn read_now(m: &Measurement, to: &ProfileName) -> bool {
    probe_of(m, to).is_some_and(|p| made_read(p, m.measured_at))
}

/// Issue #1906: a walk whose swap was due. Issue #3728: why a walk ends.
#[path = "walk_due.rs"]
mod due;
#[path = "walk_end.rs"]
mod walk_end;
use walk_end::{end, not_read};

/// The order the walk reads the candidates in.
#[path = "walk_order.rs"]
mod order;
/// Issue #4031: one login left out unread is read.
#[path = "walk_recheck.rs"]
mod recheck;

#[cfg(test)]
#[path = "tests_issue_3728_walk.rs"]
mod tests;
