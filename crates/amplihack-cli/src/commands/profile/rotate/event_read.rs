//! Issue #2909, "Wanted" item 3: fewer probes. Steps 4 and 5 of a cycle,
//! measure and then decide, and the readings a watch keeps so that a cycle
//! woken by an event reads less than one woken by `--interval`.
//!
//! A cycle that follows a limit record or a recorded reset (an event
//! cycle, [`wake_msg::Reason::event`]) reads the live login. Each other
//! login's figures come from the last reading this watch took of it
//! ([`Stored`]) while that reading can still stand for the login; a login
//! without one is read when the cycle reaches it. Issue #3728: every watch
//! cycle reads the live login and the candidates one at a time, in the
//! order and only as far as `walk_read.rs` says; the one-shot `rotate` and
//! `--dry-run` read every login. No watch cycle reads a login whose stored
//! reading shows a week spent, or its session at or above `--session-at`,
//! until a stated reset (issues #3716 and #3728, `spent_read.rs`), but for
//! the one with the oldest reading (issue #4031, `walk_recheck.rs`).
//!
//! Why a stored reading is safe to decide on. Within one window a login's
//! use rises, unless its owner has the allowance reset (issue #4031). Short
//! of that, a stored reading whose windows are all still open never shows
//! less use than the login has now: a login it shows full is still full, and
//! a login it shows with room may have less room now. The first is decided on
//! as it stands. The second is not swapped to on the stored figure alone. A
//! stored reading has no reading time in this cycle (`carried`), so the
//! freshness gate (`fresh::gate`, issue #1870) reads the chosen target again
//! before the swap and decides again on what that read finds. A target that
//! has filled up is replaced by the next, read the same way, within the
//! gate's limits. A re-read that says nothing about the login is handled by
//! the issue #2910 confirmation (`target_confirm`) as for any stale reading:
//! the target is rejected, whatever room the live login has, and the next one
//! is tried (issue #3105, `tests_issue_2909_confirm`).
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
//! `--interval` for its figures (a spent one when its turn comes), once when
//! a window it reported resets, and once before it becomes the target. The
//! live login is read every cycle.
//!
//! Logins whose identity is not yet bound (`Skip::NoAccount`) are read by
//! the one-shot `rotate` and `--dry-run`, and by a watch cycle woken by
//! `--interval` in its first read, never by a cycle woken by an event: their
//! readings never enter a decision, and the read is only for the token
//! refresh it may make.

use super::super::decide::target_seen::Extra;
use super::super::decide::{ModelAccount, Probed, Win};
use super::super::fresh::{live::old_text, read_at};
use super::super::identify::{Account, LiveId, Skip};
use super::super::ledger::high_water::reset_seen::{Lows, Rechecked};
use super::super::measure::{self, Gathered, Live};
use super::super::observe::{Measurement, Probes, Snap, model_evidence};
use super::super::spend_blocks::model_check;
use super::Ctx;
use crate::commands::profile::ProfileError;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::usage_parse::UsageWindow;
use std::collections::HashMap;
use std::time::Instant;

/// The decision on what the reads gathered.
#[path = "event_decide.rs"]
mod decide;
/// Issues #3716, #3728: which logins have no room below the lines.
#[path = "spent_read.rs"]
mod spent;
#[cfg(test)]
#[path = "tests_issue_2909_reads.rs"]
mod tests;
#[cfg(test)]
#[path = "tests_issue_2909_confirm.rs"]
mod tests_confirm;
/// Issue #3728: a watch cycle reads candidates in order until one is confirmed.
#[path = "walk_read.rs"]
pub(in crate::commands::profile::rotate) mod walk;

/// The last reading this watch took of each login, and when it was taken.
/// Held in memory for the life of the watch process only: nothing is written,
/// so a rotator that restarts reads every login in its first cycle.
#[derive(Debug, Default)]
pub struct Stored {
    probes: HashMap<ProfileName, (i64, Probed)>,
    accounts: HashMap<ProfileName, Account>,
    model_weeks: HashMap<[u8; 32], Vec<UsageWindow>>,
    /// Issue #4031: when a cycle last read each login for `walk_recheck.rs`,
    /// by the kind of read, one that failed included.
    tried: HashMap<Rechecked, i64>,
    /// Issue #4031: the first direct readings below a peak (`reset_seen.rs`).
    pub(in crate::commands::profile::rotate) lows: Lows,
}

impl Stored {
    pub fn keep_cycle(&mut self, snap: &Snap, probes: Option<&Probes>, measured_at: i64) {
        let accounts = &self.accounts;
        let same = |name: &ProfileName| match snap.measured_account(name) {
            Some(new) => accounts.get(name).is_some_and(|old| old.same(new)),
            None => true, // A skipped candidate may come back in a later cycle.
        };
        self.probes.retain(|name, _| same(name));
        self.lows.retain(|name, _| same(name)); // Issue #4031.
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
                if probe.carried {
                    self.renew_models(name, &windows); // Issue #4031.
                }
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

    /// Issue #4031: notes the login the cycle at `at` read for
    /// `walk_recheck.rs`, whatever the read gave.
    pub fn note_tried(&mut self, extra: &Extra, at: i64) {
        self.tried
            .extend(extra.rechecked.iter().map(|n| (n.clone(), at)));
    }

    /// Issue #4031: drops the model weeks of the login `key` observed before
    /// `since`. Whether any went.
    pub fn forget_models(&mut self, key: [u8; 32], since: i64) -> bool {
        let Some(windows) = self.model_weeks.get_mut(&key) else {
            return false;
        };
        let before = windows.len();
        windows.retain(|w| w.observed_at.is_none_or(|at| at >= since));
        windows.len() < before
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

    /// Issue #3728: whether the reading kept for `name` states a session or
    /// all-models window that reset after `at` and no later than `now`, so a
    /// reading of the login taken at `at` predates that reset.
    pub fn reset_since(&self, name: &ProfileName, at: i64, now: i64) -> bool {
        self.probes.get(name).is_some_and(|(_, p)| {
            let w = &p.windows;
            [&w.session, &w.week]
                .into_iter()
                .flatten()
                .any(|w| w.resets_at.is_some_and(|r| at < r && r <= now))
        })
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
    /// it. `observed_at` is when it was taken. The usage history leaves it out
    /// of the cycle's line, except a reading kept for a week above the
    /// ceiling (`history::kept_points`), which the line holds with that
    /// `observed_at`; readers that decide on its age go by that time
    /// (issue #3860).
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
/// candidate whose stored reading shows no room below the lines until a
/// stated reset is not read (issues #3716, #3728, [`spent`]). Of the rest, a
/// watch cycle reads as
/// [`walk`] says (issue #3728); the one-shot `rotate` and `--dry-run` read
/// the live login and every candidate.
///
/// Issue #2910: the decision is made with the cycle's `Extra`, built from
/// the labels of the probes this cycle made that said nothing, with one read
/// of the usage history for their last good readings. A stored reading is
/// not a probe of this cycle, so it has no label and is never replaced by a
/// last good reading: it is decided on as it stands, and the freshness gate
/// reads it again before any swap to it.
pub fn measure_and_decide(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    measure_and_decide_by(ctx, snap, measure::measure_ordered)
}

/// How a cycle reads the live login and the candidates it reads, with the
/// logins read only for a token refresh, at the cycle's clock and from the
/// instant its reads began: [`measure::measure_ordered`], or a test's
/// stand-in for it.
pub(in crate::commands::profile::rotate) type ReadFn =
    fn(&Ctx, &Snap, Live<'_>, (&[ProfileName], &[ProfileName]), i64, Instant) -> Gathered;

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
    let (to_read, spent) = spent::split(ctx, snap, &to_probe, measured_at);
    // Issue #3768: one call naming a model on each credit login with a standing credit record.
    let calls = model_check::for_cycle(ctx, snap);
    let c = decide::Cycle {
        to_probe,
        own: usize::from(live.probed()),
        calls,
        at: measured_at,
        spent: spent::marks(&spent, &ctx.settings, measured_at), // Issue #3717.
        live_elsewhere: super::super::prelude::shared_live::read(ctx), // Issue #3157.
        kept_above: spent::kept_above(&spent, &ctx.settings, measured_at), // Issue #3860.
        rechecked: None,
        text: None,
    };
    if ctx.watch && !ctx.read_only {
        return walk::measure(ctx, snap, read, live, c, (to_read, spent), &unbound);
    }
    let batch = (&to_read[..], &unbound[..]);
    let mut gathered = read(ctx, snap, live, batch, measured_at, Instant::now());
    old_text::resolve(ctx, snap, measured_at, &mut gathered.0, &mut gathered.1);
    decide::on(ctx, snap, &c, gathered, spent, None)
}

/// Whether the per-model weeks of the stored reading `p` may stand for
/// `name` now: it reports none, or they were read under the login's bound
/// account and the login's record still names that account
/// ([`model_evidence::expected`]).
pub(in crate::commands::profile::rotate) fn models_belong(
    ctx: &Ctx,
    snap: &Snap,
    name: &ProfileName,
    p: &Probed,
) -> bool {
    p.windows.week_models.is_empty()
        || snap
            .measured_account(name)
            .filter(|account| model_evidence::expected(ctx, name, account))
            .is_some_and(|account| {
                p.windows.model_account == Some(ModelAccount::Verified(account.usage_key()))
            })
}
