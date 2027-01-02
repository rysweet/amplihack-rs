//! A blocked walk pauses until the chosen target passes all checks.
//! Keep the same queue, reads and deadline across a refusal. The gate can
//! then check the next target without repeating the live step or a read.

use super::*;
use crate::commands::profile::rotate::decide::target_seen::Extra;
use crate::commands::profile::rotate::log::wake_msg;
use crate::commands::profile::rotate::measure::ProbeLabel;
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Debug, Clone)]
pub(super) struct Walk {
    pub(super) c: Cycle,
    pub(super) start: Instant,
    pub(super) deadline: Option<Instant>,
    pub(super) read: ReadFn,
    pub(super) queue: VecDeque<ProfileName>,
    pub(super) carried: Vec<(ProfileName, Probed)>,
    pub(super) got: Vec<(ProfileName, Probed)>,
    pub(super) labels: Vec<(ProfileName, ProbeLabel)>,
    pub(super) walked: Walked,
    pub(super) plan: Vec<ProfileName>,
    pub(super) kept_no_room: usize,
}

/// Decisions on the same readings share one continuation.
#[derive(Debug, Clone)]
pub(in crate::commands::profile::rotate) struct Pending(ProfileName, Arc<Walk>);

impl PartialEq for Pending {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.1, &other.1)
    }
}

impl Extra {
    /// A refused early target returns control to the walk before the gate
    /// can select a carried reading or a credit login out of order.
    pub(in crate::commands::profile::rotate) fn walk_refused(&self) -> bool {
        self.pending_walk.as_ref().is_some_and(|Pending(to, _)| {
            self.rejected.contains(to) || self.model_entry.refused.contains(to)
        })
    }
}

/// Continue the paused walk with the live reading and model checks
/// that the gate used when it refused the target.
pub(in crate::commands::profile::rotate) fn resume_walk(
    mut m: Measurement,
    ctx: &Ctx,
    snap: &Snap,
) -> Result<Measurement, ProfileError> {
    let extra = &mut m.seen.extra;
    let Some(Pending(_, pending)) = extra.pending_walk.take() else {
        return Ok(m);
    };
    let Some((live, probes)) = m.probed.take() else {
        return Ok(m);
    };
    let mut walk = Arc::unwrap_or_clone(pending);
    // An ownership refusal removes the target and any unrecorded copies
    // from the snapshot, including copies the walk has not yet reached.
    let eligible = |n: &ProfileName| snap.candidates.contains(n);
    walk.got.retain(|(n, _)| eligible(n));
    walk.queue.retain(eligible);
    walk.carried.retain(|(n, _)| eligible(n));
    walk.plan.retain(eligible);
    walk.c.to_probe.retain(eligible);
    walk.c.live_elsewhere = std::mem::take(&mut extra.live_elsewhere);
    walk.walked.rejected = std::mem::take(&mut extra.rejected);
    walk.walked.entries = std::mem::take(&mut extra.model_entry);
    walk.walked.model_unread = std::mem::take(&mut extra.model_unread);
    // A model read adds its weeks to the original usage reading.
    let mut probes: HashMap<_, _> = probes.into_iter().collect();
    for (name, probe) in &mut walk.got {
        if let Some(p) = probes.remove(name) {
            *probe = p;
        }
    }
    // The gate can try a queued login or one carried across a limit
    // event. Keep its answer in place of the queued read or old reading.
    walk.labels = std::mem::take(&mut extra.labels).into_iter().collect();
    let mut untouched = |name: &ProfileName| {
        let rejected =
            walk.walked.rejected.contains(name) || walk.walked.entries.refused.contains(name);
        let probe = probes.remove(name);
        if !rejected && probe.as_ref().is_none_or(|p| p.carried) {
            return true;
        }
        walk.got
            .push((name.clone(), probe.unwrap_or_else(Probed::failed)));
        false
    };
    walk.queue.retain(&mut untouched);
    walk.carried.retain(|(name, _)| {
        if untouched(name) {
            return true;
        }
        // A login carried across an event skipped the queue. Count the attempt
        // even if it failed. Only an answer counts as a read in due::finish.
        if !walk.plan.contains(name) && !snap.decision_overflow().iter().any(|e| &e.name == name) {
            walk.plan.push(name.clone());
        }
        false
    });
    // The first batch may have already confirmed a second target.
    let confirmed = walk
        .got
        .iter()
        .find(|(n, _)| {
            extra.confirmed.contains(n)
                && !walk.walked.entries.refused.contains(n)
                && confirms(ctx, snap, n, &walk.got, m.measured_at)
        })
        .map(|(n, _)| n.clone());
    // Replace the provisional read count, retaining the gate's reasons.
    m.fresh_lines.retain(|line| !wake_msg::is_read(line));
    walk.c.calls.1.clear();
    let mut next = walk.advance(ctx, snap, (live, extra.live_label), confirmed, None, false)?;
    next.fresh_lines.extend(m.fresh_lines);
    Ok(next)
}

impl Walk {
    pub(super) fn advance(
        mut self,
        ctx: &Ctx,
        snap: &Snap,
        live: (Probed, Option<ProbeLabel>),
        mut confirmed: Option<ProfileName>,
        rechecked: Option<ProfileName>,
        mut stays: bool,
    ) -> Result<Measurement, ProfileError> {
        let (probe, live_label) = live;
        let at = self.c.at;
        let is_credit = |n: &ProfileName| snap.decision_overflow().iter().any(|e| &e.name == n);
        let plan_done = |queue: &VecDeque<ProfileName>| queue.front().is_none_or(is_credit);
        let resumed = !self.walked.rejected.is_empty() || !self.walked.entries.refused.is_empty();
        let mut decide_now = resumed || confirmed.is_some() || plan_done(&self.queue);
        let mut blocked = false;
        let mut due = resumed;
        let mut bound = None;
        loop {
            let end = end(ctx, stays, self.deadline);
            let ended = end.is_some() || self.queue.is_empty();
            if decide_now || ended {
                let (rest, unread) = rest(ctx, snap, &self.queue, at);
                self.walked.unread = unread.len();
                let settled = if confirmed.is_some() {
                    Unread::Confirmed
                } else {
                    Unread::Settled
                };
                self.walked.why = (!self.queue.is_empty()).then_some(end.unwrap_or(settled));
                let stored = self.carried.iter().cloned().chain(rest).collect();
                let (mut probes, mut said) = (self.got.clone(), self.labels.clone());
                if let Some(label) = end.and_then(not_read) {
                    probes.extend(unread.iter().map(|n| (n.clone(), Probed::failed())));
                    said.extend(unread.into_iter().map(|n| (n, label)));
                }
                let g = (probe.clone(), live_label, probes, said);
                let mut m = decide::on(ctx, snap, &self.c, g, stored, Some(&self.walked))?;
                let cannot_run = due::blocked(&ctx.settings, snap, &m);
                // A recheck alone is a decision point only for a blocked login.
                // Otherwise wait for the next candidate in the ordinary order.
                let recheck_only = confirmed.is_some() && confirmed == rechecked;
                if recheck_only && !cannot_run && !ended && !plan_done(&self.queue) {
                    (confirmed, decide_now) = (None, false);
                    continue;
                }
                let credit_left = self.queue.iter().any(is_credit);
                due |= due::is_due(ctx, snap, &m);
                blocked = due && cannot_run;
                if stays && due {
                    // Discard the provisional 429 stay and its unread labels.
                    stays = false;
                    continue;
                }
                bound = due.then(|| due::bound(ctx, snap, &m)).flatten();
                let plans_left = due && end.is_none() && !plan_done(&self.queue);
                let early = if blocked
                    && end.is_none()
                    && confirmed.as_ref().is_some_and(|n| !is_credit(n))
                {
                    due::take_first(ctx, snap, &mut m)? && plans_left
                } else {
                    false
                };
                let step = if plans_left && !early
                    || credit_left && waits_for_credit(snap, &m, confirmed.is_some())
                {
                    Settle::ReadOn
                } else {
                    settle(&m)
                };
                if matches!(step, Settle::Done) || ended {
                    due::finish(
                        &mut m,
                        (due, &self.plan, &self.got, self.kept_no_room),
                        early,
                    );
                    if early && let Decision::Swap { to, .. } = &m.decision {
                        m.seen.extra.pending_walk = Some(Pending(to.clone(), Arc::new(self)));
                    }
                    return Ok(m);
                }
            }
            let Some(next) = self.queue.pop_front() else {
                continue;
            };
            let belongs = |p: &Probed| models_belong(ctx, snap, &next, p);
            let b = bound.filter(|_| !is_credit(&next));
            if let Some(p) = b.and_then(|b| due::kept_no_room(ctx, &next, at, b, belongs)) {
                (confirmed, decide_now) = (None, plan_done(&self.queue));
                self.carried.push((next, p));
                self.kept_no_room += 1;
                continue;
            }
            let one: (&[ProfileName], &[ProfileName]) = (std::slice::from_ref(&next), &[]);
            let (_, _, mut g, l) = (self.read)(ctx, snap, Live::Done, one, at, self.start);
            self.walked.check_text(ctx, snap, &mut g, at);
            self.got.extend(g);
            self.labels.extend(l);
            let plan_login = !is_credit(&next);
            confirmed = confirms(ctx, snap, &next, &self.got, at).then_some(next);
            decide_now = (confirmed.is_some() && (!due || blocked && plan_login))
                || (plan_login && plan_done(&self.queue));
        }
    }
}

#[cfg(test)]
impl Pending {
    pub(super) fn expire(&mut self) {
        Arc::make_mut(&mut self.1).deadline = Some(Instant::now());
    }
}
