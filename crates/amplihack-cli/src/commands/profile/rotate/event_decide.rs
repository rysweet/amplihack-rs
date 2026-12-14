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

use super::super::super::decide::Probed;
use super::super::super::decide::target_seen::{Extra, stored_full};
use super::super::super::fresh::read_at;
use super::super::super::log::wake_msg::{self, Unread};
use super::super::super::measure::Gathered;
use super::super::super::observe::{Measurement, Snap, decide_with};
use super::super::super::spend_blocks::call_check::{self, Calls};
use super::super::super::spend_blocks::model_check;
use super::super::Ctx;
use crate::commands::profile::ProfileError;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::usage_history::Spent;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// What a cycle decides with besides its reads: the candidates it could
/// read, whether the live login is read, the calls made on blocked credit
/// logins (issue #3568), when it started measuring, and the spent marks of
/// the candidates the spent rule took from a kept reading (issue #3717).
pub(super) struct Cycle<'a> {
    pub to_probe: &'a [ProfileName],
    pub own: usize,
    pub calls: &'a Calls,
    pub at: i64,
    pub spent: BTreeMap<ProfileName, Spent>,
    /// Issue #3157: the logins other rotators record as live.
    pub live_elsewhere: BTreeSet<ProfileName>,
}

/// Issue #3728: what a watch cycle's walk of the candidates adds.
#[derive(Debug, Clone, Default)]
pub(super) struct Walked {
    /// The candidates the walk made a test call on, and whether it was
    /// accepted.
    pub tested: BTreeMap<ProfileName, bool>,
    /// The candidates whose test call was not accepted: no target this cycle.
    pub rejected: BTreeSet<ProfileName>,
    /// The candidates left unread with no kept reading that could stand.
    pub unread: usize,
    /// Why the walk read no further while candidates were left; `None` when
    /// it read every candidate.
    pub why: Option<Unread>,
}

/// The decision on the live probe and the candidates' probes in `g`, with
/// `stored` the kept readings taken in place of a read. A candidate in
/// neither is left out of the decision.
pub(super) fn on(
    ctx: &Ctx,
    snap: &Snap,
    c: &Cycle<'_>,
    g: Gathered,
    stored: Vec<(ProfileName, Probed)>,
    walked: Option<&Walked>,
) -> Result<Measurement, ProfileError> {
    let (probe, live_label, read_probes, labels) = g;
    // Issue #3728: a candidate the walk read is not read again by the gate.
    let read_now: Vec<ProfileName> = (read_probes.iter())
        .filter(|(_, p)| walked.is_some() && read_at(p, c.at).is_some())
        .map(|(n, _)| n.clone())
        .collect();
    let of = c.own + c.to_probe.len();
    let unread = walked.map_or(0, |w| w.unread);
    let carried = stored.len();
    // Issue #3728: a walk that stopped early says so, whatever it left.
    let early = |w: &Unread| matches!(w, Unread::Refused | Unread::Deadline | Unread::Stop);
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
    extra.live_last_good = ctx.live_last_good(snap, &probe, c.at);
    extra.spent = c.spent.clone();
    extra.live_elsewhere = c.live_elsewhere.clone();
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
    extra.accepted = c.calls.accepted.clone();
    extra.model_accepted = c.calls.models.clone();
    extra.confirmed.extend(read_now);
    if let Some(w) = walked {
        extra.tested = w.tested.clone();
        extra.rejected.extend(w.rejected.iter().cloned());
    }
    let mut m = decide_with(ctx, snap, probe, probes, c.at, &extra)?;
    // Written after the cycle line, before the freshness gate's lines.
    m.fresh_lines.extend(line);
    let unanswered = c.calls.unanswered.iter();
    m.fresh_lines
        .extend(unanswered.map(|(n, fault)| call_check::not_lifted(n, *fault)));
    let model_unanswered = c.calls.model_unanswered.iter();
    m.fresh_lines.extend(
        model_unanswered.map(|(n, model, fault)| model_check::not_ended(n, *model, *fault)),
    );
    Ok(m)
}
