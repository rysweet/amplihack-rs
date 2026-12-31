//! Step 5 of a cycle on what its reads gathered (moved from `event_read.rs`
//! for the line budget): the cycle's [`Extra`], with its one read of the
//! usage history, and the decision.
//!
//! Issue #3728, point 3: a last good reading from the usage history that was
//! taken before a window reset that has passed, as the reading the watch
//! kept of the login states, says nothing about the login now. The history
//! records no session reset, so without this a login whose read failed after
//! its session reset was decided on its session as it stood before the
//! reset, at 100%, until a read succeeded. Such a reading is not used: the
//! login is unknown, with its probe's label, until a read shows the reset.
//!
//! The rule needs a reading this watch kept of the login that states the
//! reset (`Stored::reset_since`). A watch that has not yet read the login
//! successfully, after a restart for example, keeps none, and the history
//! states no session reset, so there the history point is still used, as
//! before, until a read of the login succeeds.

use super::super::super::decide::target_seen::{Extra, stored_full};
use super::super::super::decide::{Probed, Reading};
use super::super::super::fresh::live::old_text::older;
use super::super::super::fresh::made_read;
use super::super::super::ledger::high_water::reset_seen::Rechecked;
use super::super::super::log::wake_msg::{self, Unread};
use super::super::super::measure::Gathered;
use super::super::super::observe::{Measurement, Snap, decide_with};
use super::super::super::spend_blocks::model_check::{self, Calls};
use super::super::Ctx;
use super::spent::marks;
use crate::commands::profile::ProfileError;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::usage_history::Spent;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// What a cycle decides with besides its reads: the candidates it could
/// read, whether the live login is read, the calls naming a model made on
/// credit logins (issue #3768), when it started measuring, and the spent marks of
/// the candidates the spent rule took from a kept reading (issue #3717).
#[derive(Debug, Clone)]
pub(super) struct Cycle {
    pub to_probe: Vec<ProfileName>,
    pub own: usize,
    pub calls: Calls,
    pub at: i64,
    pub spent: BTreeMap<ProfileName, Spent>,
    /// Issue #3157: the logins other rotators record as live.
    pub live_elsewhere: BTreeSet<ProfileName>,
    /// Issue #3860: the candidates kept for a week above the ceiling alone.
    pub kept_above: Vec<ProfileName>,
    /// Issue #4031: the login read for `walk_recheck.rs`.
    pub rechecked: Option<Rechecked>,
    /// Issue #4031: what its `/usage` text answered, when it was read by it.
    pub text: Option<(ProfileName, Probed)>,
}

/// Issue #3728: what a watch cycle's walk of the candidates adds.
#[derive(Debug, Clone, Default)]
pub(super) struct Walked {
    /// The candidates left unread with no kept reading that could stand.
    pub unread: usize,
    /// Why the walk read no further while candidates were left; `None` when
    /// it read every candidate.
    pub why: Option<Unread>,
    /// Candidates whose one read gave older fallback figures (#4167).
    pub older_text: BTreeSet<ProfileName>,
    /// Model checks already made before returning to the unread candidates.
    pub rejected: BTreeSet<ProfileName>,
    pub model_unread: BTreeSet<ProfileName>,
    pub entries: super::super::super::spend_blocks::model_entry::Entries,
}

impl super::Stored {
    /// Compare only against a reading of the account in this snapshot.
    /// A clock step back invalidates a reading dated in the future.
    pub(in crate::commands::profile::rotate) fn older_text(
        &self,
        snap: &Snap,
        name: &ProfileName,
        p: &Probed,
        at: i64,
    ) -> bool {
        snap.measured_account(name)
            .is_some_and(|a| self.accounts.get(name).is_some_and(|old| old.same(a)))
            && self
                .kept(name)
                .is_some_and(|(t, held)| t <= at && older(held, p, at))
    }
}

impl Walked {
    /// Check each batch before it can end the walk or confirm a target.
    /// A usable prior reading still ranks, with its original observation time.
    pub(super) fn check_text(
        &mut self,
        ctx: &Ctx,
        snap: &Snap,
        probes: &mut [(ProfileName, Probed)],
        at: i64,
    ) {
        for (name, p) in probes {
            // A result collected from a previous cycle is carried, so it
            // cannot confirm a move, but its figures would still rank.
            if p.text && (p.carried || made_read(p, at)) && ctx.stored.older_text(snap, name, p, at)
            {
                self.older_text.insert(name.clone());
                *p = ctx
                    .stored
                    .usable(name, at, i64::MAX)
                    .filter(|kept| super::models_belong(ctx, snap, name, kept))
                    .unwrap_or_else(Probed::failed);
            }
        }
    }
}

/// The decision on the live probe and the candidates' probes in `g`, with
/// `stored` the kept readings taken in place of a read. A candidate in
/// neither is left out of the decision.
pub(super) fn on(
    ctx: &Ctx,
    snap: &Snap,
    c: &Cycle,
    g: Gathered,
    stored: Vec<(ProfileName, Probed)>,
    walked: Option<&Walked>,
) -> Result<Measurement, ProfileError> {
    let (mut probe, live_label, mut read_probes, labels) = g;
    let live = snap.measured_live().map(|n| (n, &mut probe));
    let read = read_probes.iter_mut().map(|(n, p)| (&*n, p));
    drop_old_weeks(ctx, live.into_iter().chain(read), c.at);
    // Issue #3728: a candidate the walk read is not read again by the gate.
    // Issue #3848: only a read made counts; a walk read served a stored
    // (passive or cached) reading leaves the target to the gate's read.
    let read_now: Vec<ProfileName> = (read_probes.iter())
        .filter(|(_, p)| walked.is_some() && made_read(p, c.at))
        .map(|(n, _)| n.clone())
        .collect();
    let of = c.own + c.to_probe.len();
    let unread = walked.map_or(0, |w| w.unread);
    let carried = stored.len();
    // Issue #3728: a walk that stopped early says so, whatever it left.
    let early = |w: &Unread| matches!(w, Unread::LiveRefused | Unread::Deadline | Unread::Stop);
    let line = match walked.and_then(|w| w.why) {
        Some(why) if unread > 0 || early(&why) => {
            let read = of - carried - unread;
            Some(wake_msg::walked(read, of, carried, unread, why))
        }
        _ => (carried > 0).then(|| wake_msg::stored(of - carried, of)),
    };
    let platform = snap.platform();
    let mut got: HashMap<ProfileName, Probed> = read_probes.into_iter().chain(stored).collect();
    let mut probes: Vec<(ProfileName, Probed)> = c
        .to_probe
        .iter()
        .filter_map(|n| got.remove(n).map(|p| (n.clone(), p)))
        .collect();
    if let Some(p) = platform.filter(|p| snap.candidates.contains(p)) {
        probes.push((p.clone(), Probed::platform()));
    }
    let mut spent = c.spent.clone();
    if let Some((n, text)) = &c.text
        && let Some(read) = probes.iter_mut().find(|(name, _)| name == n)
        && takes_weeks(&mut read.1, text, c.at)
        && spent.remove(n).is_some()
    {
        spent.extend(marks(std::slice::from_ref(read), &ctx.settings, c.at));
    }
    // Issue #2910: the cycle's one read of the usage history, for the last
    // good readings of the candidates whose probe said nothing. Issue #3105:
    // with the times of the watch's kept readings, so no older reading is
    // decided on.
    let mut extra = Extra::for_cycle(
        ctx.store.root(),
        labels,
        ctx.stored.times(c.at),
        &snap.decision_overflow(),
        snap.measured_live(),
        c.at,
    );
    if let Some(points) = extra.last_good.as_mut() {
        points.retain(|n, lg| !ctx.stored.reset_since(n, lg.at, c.at)); // Issue #3728.
    }
    extra.live_label = live_label;
    extra.spent = spent;
    extra.live_elsewhere = c.live_elsewhere.clone();
    extra.kept_above = c.kept_above.clone();
    extra.rechecked = c.rechecked.clone();
    // Issue #3538: the stored readings of the plan logins whose probe failed.
    let kept = |n: &ProfileName| ctx.stored.kept(n).map(|(at, p)| (at, p.windows.clone()));
    let (root, overflow) = (ctx.store.root(), snap.decision_overflow());
    extra.full = stored_full::for_cycle(
        root,
        &ctx.settings,
        &probes,
        &overflow,
        snap.measured_live(),
        kept,
        c.at,
    );
    extra.model_accepted = c.calls.0.clone();
    extra.limited = ctx.limited.clone(); // Issue #3997: this cycle's limit events.
    extra.confirmed.extend(read_now);
    if let Some(walked) = walked {
        extra.older_text.clone_from(&walked.older_text);
        extra.rejected.clone_from(&walked.rejected);
        extra.confirmed.retain(|n| !walked.rejected.contains(n));
        extra.model_unread.clone_from(&walked.model_unread);
        extra.model_entry.clone_from(&walked.entries);
    }
    let mut m = decide_with(ctx, snap, probe, probes, c.at, &extra)?;
    // Written after the cycle line, before the freshness gate's lines.
    m.fresh_lines.extend(line);
    let model_unanswered = c.calls.1.iter();
    m.fresh_lines.extend(
        model_unanswered.map(|(n, model, fault)| model_check::not_ended(n, *model, *fault)),
    );
    Ok(m)
}

/// Issue #4031: takes the model weeks off each `/usage` text answer in `read`,
/// made in the cycle at `at`, that is older than the reading the watch kept of
/// its login (issue #3431). Its weeks are as old as its other figures, so they
/// end no recorded limit.
fn drop_old_weeks<'a>(
    ctx: &Ctx,
    read: impl Iterator<Item = (&'a ProfileName, &'a mut Probed)>,
    at: i64,
) {
    for (name, p) in read.filter(|(_, p)| p.text && made_read(p, at)) {
        let kept = ctx.stored.kept(name);
        if kept.is_some_and(|(_, held)| older(held, p, at)) {
            p.set_model_weeks(Vec::new());
        }
    }
}

/// Issue #4031: gives the login's reading `p` the model weeks of its `/usage`
/// text, unless the text shows none or is older than `p`, or `p` says nothing
/// or is a text answer of the cycle itself. Whether it took them.
fn takes_weeks(p: &mut Probed, text: &Probed, at: i64) -> bool {
    let weeks = &text.windows.week_models;
    let silent = p.reading == Reading::Failed || p.unknown || p.still_running;
    if silent || weeks.is_empty() || p.text && made_read(p, at) || older(p, text, at) {
        return false;
    }
    p.set_model_weeks(weeks.clone());
    p.windows.model_account = text.windows.model_account;
    true
}
