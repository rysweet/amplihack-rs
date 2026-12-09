//! Issue #2909, "Wanted" item 3: fewer probes. Steps 4 and 5 of a cycle,
//! measure and then decide, and the readings a watch keeps so that a cycle
//! woken by an event reads less than one woken by `--interval`.
//!
//! A cycle that follows a limit record or a recorded reset (an event
//! cycle, [`wake_msg::Reason::event`]) reads the live login. Each other
//! login's figures come from the last reading this watch took of it
//! ([`Stored`]) while that reading can still stand for the login; a login
//! without one is read, as in every cycle. An interval cycle, the first
//! cycle of a watch, the one-shot `rotate` and `--dry-run` read every login,
//! except that no watch cycle reads a login whose stored reading shows a week
//! spent until a stated reset (issue #3716, `spent_read.rs`).
//!
//! Why a stored reading is safe to decide on. Within one window a login's
//! use only rises until that window resets. While every window a stored
//! reading reports is still open, the reading never shows less use than the
//! login has now: a login it shows full is still full, and a login it shows
//! with room may have less room now. The first is decided on as it stands.
//! The second is not swapped to on the stored figure alone. A stored reading
//! has no reading time in this cycle (`carried`), so the freshness gate
//! (`fresh::gate`, issue #1870) reads the chosen target again before the
//! swap and decides again on what that read finds. A target that has filled
//! up is replaced by the next, read the same way, within the gate's limits.
//! A re-read that says nothing about the login is handled by the issue #2910
//! confirmation (`target_confirm`) as for any stale reading: the target is
//! rejected, whatever room the live login has, and the next one is tried
//! (issue #3105, `tests_issue_2909_confirm`).
//!
//! A kept reading is never replaced by an older one (issue #3105), so what a
//! watch keeps is the newest reading it has seen of each login. A failed,
//! unknown or spend-limit probe has no figures and never moves it forward.
//!
//! A stored reading is never replaced by a last good reading (issue #2910):
//! it is not a probe of this cycle, so it has no probe label. Only the
//! readings this watch's own probes took are kept ([`Stored::keep`] reads
//! `Measurement::probed`, which a last good reading never enters).
//!
//! A stored reading stands for a login only while it was read no more than
//! `--interval` seconds ago and every window it reports has a known reset
//! still to come. So an event cycle never decides on figures older than an
//! interval cycle would have used, a window with no known reset is read
//! again, and so is a login whose window has reset since, which is how a
//! login comes back. Each login is therefore read at most once per
//! `--interval` for its figures (a spent one only once a window it reported
//! resets), once when a window it reported resets, and once before it
//! becomes the target. The live login is read every cycle.
//!
//! Logins whose identity is not yet bound (`Skip::NoAccount`) are read only
//! by a cycle that reads every login: their readings never enter a decision,
//! and the read is only for the token refresh it may make.

use super::super::decide::target_seen::{Extra, stored_full};
use super::super::decide::{ModelAccount, Probed, Win};
use super::super::fresh::read_at;
use super::super::identify::{Account, LiveId, Skip};
use super::super::log::wake_msg;
use super::super::measure::{self, Gathered, Live};
use super::super::observe::{Measurement, Probes, Snap, decide_with, model_evidence};
use super::super::spend_blocks::call_check;
use super::Ctx;
use crate::commands::profile::ProfileError;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::usage_parse::UsageWindow;
use std::collections::HashMap;

/// Issue #3716: a spent login is not read again before its stated reset.
#[path = "spent_read.rs"]
mod spent;
#[cfg(test)]
#[path = "tests_issue_2909_reads.rs"]
mod tests;
#[cfg(test)]
#[path = "tests_issue_2909_confirm.rs"]
mod tests_confirm;

/// The last reading this watch took of each login, and when it was taken.
/// Held in memory for the life of the watch process only: nothing is written,
/// so a rotator that restarts reads every login in its first cycle.
#[derive(Debug, Default)]
pub struct Stored {
    probes: HashMap<ProfileName, (i64, Probed)>,
    accounts: HashMap<ProfileName, Account>,
    model_weeks: HashMap<[u8; 32], Vec<UsageWindow>>,
}

impl Stored {
    pub fn keep_cycle(&mut self, snap: &Snap, probes: Option<&Probes>, measured_at: i64) {
        self.probes.retain(|name, _| {
            let Some(account) = snap.measured_account(name) else {
                // A skipped candidate may come back in a later cycle.
                return true;
            };
            self.accounts.get(name).is_some_and(|old| old.same(account))
        });
        if let Some((live, candidates)) = probes {
            let named = snap
                .measured_live()
                .into_iter()
                .map(|name| (name, live))
                .chain(candidates.iter().map(|(name, probe)| (name, probe)));
            for (name, probe) in named {
                let Some(ModelAccount::Verified(key)) = probe.windows.model_account else {
                    continue;
                };
                if !snap
                    .measured_account(name)
                    .is_some_and(|a| a.usage_key() == key)
                {
                    continue;
                }
                if probe.unknown || probe.reading == super::super::decide::Reading::Failed {
                    continue;
                }
                let windows: Vec<_> = probe
                    .windows
                    .week_models
                    .iter()
                    .filter(|w| w.resets_at.is_some_and(|r| r > measured_at))
                    .cloned()
                    .collect();
                self.model_weeks.insert(key, windows);
            }
        }
        self.model_weeks.retain(|_, windows| {
            windows.retain(|w| w.resets_at.is_some_and(|r| r > measured_at));
            !windows.is_empty()
        });
        self.keep(snap.measured_live(), probes, measured_at);
        self.accounts.extend(
            self.probes
                .keys()
                .filter_map(|name| Some((name.clone(), snap.measured_account(name)?.clone()))),
        );
    }

    pub fn models(&self, key: [u8; 32]) -> Option<&[UsageWindow]> {
        self.model_weeks.get(&key).map(Vec::as_slice)
    }

    /// Keeps each reading in `probes` that has a reading time in the cycle
    /// that measured from `measured_at` ([`read_at`]), the live probe under
    /// `live`. A probe with none (failed, unknown, still running, or itself a
    /// stored reading) leaves what is kept for its login as it was, and so
    /// does one older than the reading kept (issue #3105). A reading of the
    /// same time replaces it, and so does any reading when the kept one is
    /// dated after `measured_at` (the clock stepped back).
    pub fn keep(&mut self, live: Option<&ProfileName>, probes: Option<&Probes>, measured_at: i64) {
        let Some((live_probe, others)) = probes else {
            return;
        };
        let named = live
            .map(|n| (n, live_probe))
            .into_iter()
            .chain(others.iter().map(|(n, p)| (n, p)));
        for (name, p) in named {
            let Some(at) = read_at(p, measured_at) else {
                continue;
            };
            let previous = self.probes.get(name);
            if !previous.is_some_and(|(held, _)| at < *held && *held <= measured_at) {
                let mut kept = p.clone();
                if kept
                    .windows
                    .week_models
                    .iter()
                    .any(|w| w.resets_at.is_none())
                {
                    let dated = kept
                        .windows
                        .week_models
                        .iter()
                        .filter(|w| w.resets_at.is_some())
                        .cloned()
                        .collect();
                    kept.set_model_weeks(dated);
                }
                self.probes.insert(name.clone(), (at, kept));
            }
        }
    }

    /// Issue #3538: the reading kept for `name`, with when it was taken.
    pub fn kept(&self, name: &ProfileName) -> Option<(i64, &Probed)> {
        self.probes.get(name).map(|(at, p)| (*at, p))
    }

    /// When each kept reading was taken, leaving out any dated after `now`
    /// (the clock stepped back): the newest reading time this watch holds of
    /// each login, for `Extra::for_cycle` (issue #3105).
    pub fn times(&self, now: i64) -> Vec<(ProfileName, i64)> {
        self.probes
            .iter()
            .filter(|(_, (at, _))| *at <= now)
            .map(|(n, (at, _))| (n.clone(), *at))
            .collect()
    }

    /// The reading kept for `name`, for an event cycle at `now`, when it can
    /// still stand for the login: taken no more than `max_age` seconds before
    /// `now` and not after it, reporting at least one window, and with every
    /// window it reports resetting after `now`. A reading with no window, or
    /// with a window whose reset is unknown, never stands.
    ///
    /// It comes back marked `carried`, so it has no reading time in this
    /// cycle and the freshness gate reads the login again before any swap to
    /// it. `observed_at` is when it was taken, so the usage history dates it
    /// by its real age and never as a reading of this cycle.
    pub fn usable(&self, name: &ProfileName, now: i64, max_age: i64) -> Option<Probed> {
        let (at, p) = self.probes.get(name)?;
        let age = now.checked_sub(*at)?;
        let open = |w: &Option<Win>| {
            w.as_ref()
                .is_none_or(|w| w.resets_at.is_some_and(|r| now < r))
        };
        let reported = p.windows.session.is_some() || p.windows.week.is_some();
        if !(0..=max_age).contains(&age)
            || !reported
            || !open(&p.windows.session)
            || !open(&p.windows.week)
        {
            return None;
        }
        let mut p = p.clone();
        p.carried = true;
        p.observed_at = Some(*at);
        Some(p)
    }

    /// `candidates` split into the logins an event cycle at `now` reads and
    /// the [`usable`](Self::usable) readings of the rest, each in the order of
    /// `candidates`.
    pub fn split(
        &self,
        candidates: &[ProfileName],
        now: i64,
        max_age: i64,
    ) -> (Vec<ProfileName>, Vec<(ProfileName, Probed)>) {
        let (mut read, mut stored) = (Vec::new(), Vec::new());
        for c in candidates {
            match self.usable(c, now, max_age) {
                Some(p) => stored.push((c.clone(), p)),
                None => read.push(c.clone()),
            }
        }
        (read, stored)
    }
}

/// Steps 4 and 5 of a cycle: measure without the lock, then decide. A
/// candidate whose stored reading shows a week spent until a stated reset is
/// not read (issue #3716, [`spent`]). Of the rest, an event cycle
/// (`Ctx::event`) reads as [`event_reads`] says; every other cycle reads the
/// live login and every candidate.
///
/// Issue #2910: the decision is made with the cycle's [`Extra`], built from
/// the labels of the probes this cycle made that said nothing, with one read
/// of the usage history for their last good readings. A stored reading is
/// not a probe of this cycle, so it has no label and is never replaced by a
/// last good reading: it is decided on as it stands, and the freshness gate
/// reads it again before any swap to it.
pub fn measure_and_decide(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    measure_and_decide_by(ctx, snap, measure::measure_ordered)
}

/// How a cycle reads the live login and the candidates it reads:
/// [`measure::measure_ordered`], or a test's stand-in for it.
pub(in crate::commands::profile::rotate) type ReadFn =
    fn(&Ctx, &Snap, Live<'_>, &[ProfileName], &[ProfileName], i64) -> Gathered;

/// [`measure_and_decide`] with the reads made by `read`.
pub(in crate::commands::profile::rotate) fn measure_and_decide_by(
    ctx: &Ctx,
    snap: &Snap,
    read: ReadFn,
) -> Result<Measurement, ProfileError> {
    let measured_at = (ctx.now)();
    let platform = snap.platform();
    let live = match &snap.live {
        // Issue #2218: before the API-key case, so an excluded API-key
        // profile is moved off as well.
        LiveId::Known(_) if snap.live_excluded => Live::Excluded,
        _ if snap.platform_live() => Live::Platform,
        LiveId::Known(n) => Live::Profile(n),
        _ => Live::Unowned,
    };
    // The API-key profile is never probed: it gets its synthetic reading,
    // and it is in the overflow order, so never in the plan pool.
    let to_probe: Vec<ProfileName> = snap
        .candidates
        .iter()
        .filter(|c| Some(*c) != platform)
        .cloned()
        .collect();
    // Keep the existing usage reader's refresh opportunity for otherwise
    // eligible OAuth logins. Their readings cannot enter this decision:
    // a later cycle must first bind identity to the refreshed credentials.
    let unbound: Vec<ProfileName> = snap
        .skips
        .iter()
        .filter(|(_, reason)| matches!(reason, Skip::NoAccount))
        .map(|(name, _)| name.clone())
        .collect();
    let own = usize::from(live.probed());
    let (to_read, spent) = spent::split(ctx, snap, &to_probe, measured_at);
    let marks = spent::marks(&spent, &ctx.settings, measured_at); // Issue #3717.
    let ((probe, live_label, read_probes, labels), mut stored) = if ctx.event {
        event_reads(ctx, snap, live, &to_read, measured_at, read)
    } else {
        let gathered = read(ctx, snap, live, &to_read, &unbound, measured_at);
        (gathered, Vec::new())
    };
    stored.extend(spent);
    let of = own + to_probe.len();
    let line = (!stored.is_empty()).then(|| wake_msg::stored(of - stored.len(), of));
    let mut got: HashMap<ProfileName, Probed> = read_probes.into_iter().chain(stored).collect();
    let mut probes: Vec<(ProfileName, Probed)> = to_probe
        .iter()
        .filter_map(|c| got.remove(c).map(|p| (c.clone(), p)))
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
        ctx.stored.times(measured_at),
        &snap.decision_overflow(),
        snap.measured_live(),
        measured_at,
    );
    extra.live_label = live_label;
    extra.live_last_good = ctx.live_last_good(snap, &probe, measured_at);
    extra.spent = marks;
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
        measured_at,
    );
    // Issue #3568: one call on each credit login a step's block stands on.
    let calls = call_check::for_cycle(ctx, snap);
    extra.accepted = calls.accepted;
    let mut m = decide_with(ctx, snap, probe, probes, measured_at, &extra)?;
    // Written after the cycle line, before the freshness gate's lines.
    m.fresh_lines.extend(line);
    let unanswered = calls.unanswered.iter();
    m.fresh_lines
        .extend(unanswered.map(|(n, fault)| call_check::not_lifted(n, *fault)));
    Ok(m)
}

/// An event cycle's reads: the live login, and each of `candidates` that has
/// no [`Stored::usable`] reading, within `--interval`. The probes of the
/// logins read come back with the labels of the reads that said nothing
/// (issue #2910; a stored reading has none), and beside them the stored
/// readings taken in place of a read.
fn event_reads(
    ctx: &Ctx,
    snap: &Snap,
    live: Live<'_>,
    candidates: &[ProfileName],
    measured_at: i64,
    read: ReadFn,
) -> (Gathered, Vec<(ProfileName, Probed)>) {
    let max_age = i64::try_from(ctx.settings.interval).unwrap_or(i64::MAX);
    let (mut to_read, mut stored) = ctx.stored.split(candidates, measured_at, max_age);
    stored.retain(|(name, p)| {
        let same = models_belong(ctx, snap, name, p);
        if !same {
            to_read.push(name.clone());
        }
        same
    });
    (read(ctx, snap, live, &to_read, &[], measured_at), stored)
}

/// Whether the per-model weeks of the stored reading `p` may stand for
/// `name` now: it reports none, or they were read under the login's bound
/// account and the login's record still names that account
/// ([`model_evidence::expected`]).
fn models_belong(ctx: &Ctx, snap: &Snap, name: &ProfileName, p: &Probed) -> bool {
    p.windows.week_models.is_empty()
        || snap
            .measured_account(name)
            .filter(|account| model_evidence::expected(ctx, name, account))
            .is_some_and(|account| {
                p.windows.model_account == Some(ModelAccount::Verified(account.usage_key()))
            })
}
