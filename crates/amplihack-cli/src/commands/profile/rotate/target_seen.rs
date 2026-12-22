//! What a cycle saw of each login and why it was or was not a target (issue
//! #2910): the probe labels and last good readings the decision uses
//! ([`Extra`]), and the standing of every plan login for the cycle line, the
//! no-target line and the stay notes ([`Seen`]).
//!
//! [`Extra`] is built once a cycle at the edge ([`Extra::for_cycle`], the one
//! history read) and passed to every decision of the cycle, so the decision
//! itself opens no file and the live step, the gate and revalidation all
//! decide on the same last good readings. None of these types is persisted.
//!
//! Issue #3105: [`Extra`] also holds the newest reading time the rotator
//! already has for each candidate (the watch's kept readings and the history
//! points read for the cycle). A dated reading older than that is
//! superseded: never ranked, never substituted and never swapped on.

use super::super::damp::high_use::Evidence;
use super::super::damp::hold_end::HoldEnd;
use super::super::identify::Skip;
use super::super::measure::ProbeLabel;
use super::super::observe::Snap;
use super::super::overflow::ServeWay;
use super::last_good::{LastGood, last_good};
use super::target::{NoMove, Unfit, fit};
use super::target_confirm::Unconfirmed;
use super::{Measured, Probed, Reading, Windows};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::overflow::OverflowEntry;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

/// Issue #3538: plan logins a stored reading counts full.
#[path = "stored_full.rs"]
pub(in crate::commands::profile::rotate) mod stored_full;

#[path = "target_basis.rs"]
mod basis;
pub use basis::Basis;
#[path = "target_reading_used.rs"]
mod used;
pub use used::reading_used;

/// The cycle's extra inputs to the decision.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Extra {
    /// One snapshot of stored model weeks, shared by the cycle's decisions.
    pub(in crate::commands::profile::rotate) model_evidence:
        Option<Arc<BTreeMap<ProfileName, super::super::observe::model_evidence::Known>>>,
    /// The label of the live probe, for the cycle log.
    pub live_label: Option<ProbeLabel>,
    /// Targets directly confirmed in this cycle, also used during the
    /// locked revalidation, which cannot probe another target.
    pub confirmed: BTreeSet<ProfileName>,
    /// The label of each candidate whose probe said nothing about its room.
    pub labels: BTreeMap<ProfileName, ProbeLabel>,
    /// Candidates rejected at confirmation for an unknown reading: their
    /// last good reading is no longer used in this cycle.
    pub rejected: BTreeSet<ProfileName>,
    /// Issue #2820, kept for a live login that cannot run (#3848 ruling):
    /// the candidate the gate took on the reading the decision used after
    /// its read failed, with why, so the gate under the lock (revalidation)
    /// takes it again rather than staying.
    pub unconfirmed: BTreeMap<ProfileName, Unconfirmed>,
    /// Last good readings of the labelled candidates; `None` when the history
    /// was not read, so nothing is substituted.
    pub last_good: Option<BTreeMap<ProfileName, LastGood>>,
    /// The newest reading time already held for each candidate (issue
    /// #3105): its kept reading, or its history point if that is newer.
    pub newest: BTreeMap<ProfileName, i64>,
    /// Issue #3538: the plan candidates whose probe failed and whose newest
    /// stored reading shows a window full until a stated reset still ahead,
    /// with that reading's windows (`stored_full::for_cycle`). In a
    /// decision's `Seen`, only the logins that decision counted full.
    pub full: BTreeMap<ProfileName, Windows>,
    /// Issue #3538: for a move onto a credit login, the eligible plan logins,
    /// the live one included, at or above `--session-at` that it passed over
    /// (`target::near_names`), which its `per-token` line names.
    pub near: Vec<ProfileName>,
    /// Issue #3627: the credit logins whose call before a move to them was
    /// accepted this cycle, with when (`credit_entry::check`). Each is called
    /// at most once a cycle.
    pub accepted: BTreeMap<ProfileName, i64>,
    /// Issue #3997: the logins a limit event names this cycle, each with its
    /// limit kind token (`spend_blocks::kind_label` names it): a limit a step,
    /// the stop hook, `profile note-limit` or an API-key error handed to this
    /// cycle (`step_handoff::apply_pending`). Each has no room for this cycle
    /// only (`Extra::kept_out`); nothing is stored.
    pub limited: BTreeMap<ProfileName, &'static str>,
    /// Issue #3627: the credit logins whose call before a move to them was
    /// not accepted this cycle (`credit_entry::check`). The decision counts
    /// each as a login without room.
    pub declined: BTreeSet<ProfileName>,
    /// Issue #3768: the calls naming a model on a credit login that were
    /// accepted this cycle (`model_check::for_cycle`). Each ends that
    /// login's credit record for the model.
    pub(in crate::commands::profile::rotate) model_accepted:
        super::super::spend_blocks::model_check::ModelCalls,
    /// Issue #3768: the credit logins with a standing record of a limit on
    /// a model a step is waiting on, passed over for another credit login
    /// (`model_avoid::check`). Counted as [`declined`](Self::declined) is.
    pub(in crate::commands::profile::rotate) model_avoided: BTreeSet<ProfileName>,
    /// Issue #3818: the logins this cycle's entry calls naming the host's
    /// model allowed and refused (`model_entry`). A refused one is counted
    /// as [`declined`](Self::declined) is (`Extra::kept_out`).
    pub(in crate::commands::profile::rotate) model_entry:
        super::super::spend_blocks::model_entry::Entries,
    /// Issue #3717: the candidates this cycle took from a kept reading that shows a week spent
    /// until a stated reset (`spent_read.rs`), with when no spending window of it is left and the
    /// week it then holds. The usage history records them as spent (`history::record`); no decision
    /// reads it.
    pub(in crate::commands::profile::rotate) spent:
        BTreeMap<ProfileName, crate::commands::profile::usage_history::Spent>,
    /// Issue #3157: the logins other rotators record as live, read once a cycle (`shared_live::read`)
    /// and again for a swap (`read_again`); each ranks after every login of its kind with room.
    pub live_elsewhere: BTreeSet<ProfileName>,
    /// Issue #3860: the candidates taken from a kept reading for a week above
    /// the ceiling alone (`spent_read::kept_above`), for the history line.
    pub(in crate::commands::profile::rotate) kept_above: Vec<ProfileName>,
    /// Issue #3860: the confirmed login that regains first (`fresh_regain.rs`).
    pub(in crate::commands::profile::rotate) regains_first: Option<ProfileName>,
    /// Issue #4031: the login this cycle read for `walk_recheck.rs`, whatever the read gave.
    pub(in crate::commands::profile::rotate) rechecked: Option<ProfileName>,
}

impl Extra {
    /// The cycle's `Extra`: `labels` from the measurement, and the last good
    /// readings of the labelled candidates that are neither the live login
    /// nor an overflow profile, from one read of the usage history. With no
    /// such candidate the history is not read. `kept` is when the watch took
    /// the reading it keeps of each login (`Stored::times`, empty for the
    /// one-shot `rotate`); with the history points it gives
    /// [`newest`](Self::newest), for the same candidates.
    pub fn for_cycle(
        root: &Path,
        labels: Vec<(ProfileName, ProbeLabel)>,
        kept: Vec<(ProfileName, i64)>,
        overflow: &[OverflowEntry],
        live: Option<&ProfileName>,
        now: i64,
    ) -> Self {
        let candidate = |n: &ProfileName| Some(n) != live && !overflow.iter().any(|e| &e.name == n);
        let labels: BTreeMap<ProfileName, ProbeLabel> = labels.into_iter().collect();
        let names: Vec<ProfileName> = labels.keys().filter(|n| candidate(n)).cloned().collect();
        let last_good = (!names.is_empty()).then(|| last_good(root, &names, now));
        let mut newest: BTreeMap<ProfileName, i64> =
            kept.into_iter().filter(|(n, _)| candidate(n)).collect();
        for (n, lg) in last_good.iter().flatten() {
            let at = newest.entry(n.clone()).or_insert(lg.at);
            *at = (*at).max(lg.at);
        }
        Self {
            labels,
            last_good: last_good.map(|lg| super::last_good::drop_reset(root, lg, now)),
            newest,
            ..Self::default()
        }
    }

    /// How many seconds a reading of `name` taken at `at` is older than the
    /// newest one already held for it; `None` when it is not strictly older.
    pub fn older_by(&self, name: &ProfileName, at: i64) -> Option<u64> {
        let newest = *self.newest.get(name)?;
        (at < newest).then(|| newest.abs_diff(at))
    }

    /// The last good reading that stands in for `name`'s failed probe `p`:
    /// only for an unknown, labelled probe that read nothing, never for a
    /// login rejected at confirmation, and never when a newer reading of
    /// the login is already held (issue #3105).
    pub fn substitute(&self, name: &ProfileName, p: &Probed) -> Option<&LastGood> {
        if p.reading != Reading::Failed || !p.unknown || p.spend_limit {
            return None;
        }
        if self.rejected.contains(name) || !self.labels.contains_key(name) {
            return None;
        }
        let lg = self.last_good.as_ref()?.get(name)?;
        self.older_by(name, lg.at).is_none().then_some(lg)
    }
}

/// One plan login's standing in the cycle.
#[derive(Debug, Clone, PartialEq)]
pub struct Standing {
    pub basis: Basis,
    /// Its room now, or why it is not eligible, on the reading used.
    pub fit: Result<u8, Unfit>,
}

/// What the cycle saw, for its lines and for the swap step.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Seen {
    pub extra: Extra,
    /// Evidence for a failed-probe swap made during the post-swap hold, or
    /// for a swap after a failed live re-read (issue #3489).
    pub(in crate::commands::profile::rotate) failed_probe_use: Option<Evidence>,
    /// Issue #3728, point 13: what let a swap through the post-swap hold.
    pub hold_ended: Option<HoldEnd>,
    /// Every plan login the cycle measured, and every one it skipped without
    /// reading (issue #2910), so a login whose room was never read is counted.
    pub logins: BTreeMap<ProfileName, Standing>,
    /// The decision may make a confirmed organisation crossing.
    pub may_cross: bool,
    /// Why an ALERT decision did not move.
    pub why: Option<NoMove>,
    /// Issue #2820, kept for a live login that cannot run (#3848 ruling):
    /// the swap target taken on the reading the decision used, and why.
    pub unconfirmed: Option<(ProfileName, Unconfirmed)>,
    /// Issue #3997: the limit kind token of this cycle's limit event on the live plan login. It
    /// makes a swap due (`fresh::due`); a target is still taken only on a read for the swap (#3848).
    pub live_limited: Option<&'static str>,
    /// Issue #3994: the live plan login's read failed and this shows it has no room; as `live_limited`.
    pub live_no_room: Option<super::super::settings::live_no_room::Evidence>,
    /// Issue #3558: the plan logins whose stored reset has passed that the
    /// decision waits on (`overflow::Verdict::passed`), for the target
    /// confirmation to read again before it settles the decision.
    pub passed: Vec<ProfileName>,
    /// The overflow decision found usable credit, possibly deferred by its
    /// reset-wait or unknown-plan rules. Used by the fallback diagnostic.
    pub credit_available: bool,
    /// Issue #3689: the plan login the overflow rule took ahead of overflow
    /// with its spent model (`overflow::Verdict::model_way`); the confirming
    /// reread does not reject it for that week. Its swap line names the model.
    pub model_way: Option<(ProfileName, String)>,
    /// Issue #3758: why a move off a login that cannot serve took a plan login
    /// without session room (`overflow::Verdict::serve_way`), for its swap line.
    pub serve_way: Option<ServeWay>,
    /// Issue #3860: the login above the ceiling a move took as weekly room
    /// (`overflow::Verdict::above_ceiling`), for its swap line.
    pub above_ceiling: Option<ProfileName>,
    /// `--target-week-max`, for the lines.
    pub week_max: u8,
    /// Issue #3728: the live login is a credit login with no room this cycle
    /// (`overflow::Verdict::live_spent`), so it cannot still run.
    pub live_spent: bool,
    /// Issue #3736: the live credit login is at a threshold or projected to
    /// reach `--session-at` (`overflow::Verdict::move_due`); it can still run.
    pub move_due: bool,
    /// Issue #3736: the plan logins held back by the session line
    /// (`overflow::Verdict::session_line`), which the ALERT line names.
    pub session_line: Vec<ProfileName>,
    /// Issue #3799: the decision judged the live login (`live_model_week`); `walk_due` follows.
    pub live_judged: bool,
    /// Issue #3885: the note naming the counted model a move was due for, for the swap line.
    pub model_counted: Option<String>,
    /// Issue #3733: the one credit login kept out only by its running session
    /// that the overflow rule would take were it free (`credit_pointer::pointable`).
    pub credit_pointable: Option<ProfileName>,
    /// Issue #3885: the live login has fresh room with no named week counted
    /// (`live_model_week::fresh_apart`), which ends that pointer.
    pub live_fresh: bool,
    /// Issue #3885: the move turns on a credit login not read yet (`Passed::credit_wait`).
    pub credit_wait: bool,
    /// Issue #3879: the live login is on an exemption and has to be left (`damp::must_leave`);
    /// after a 429 it cannot run (`fresh_unconfirmed::stuck`).
    pub live_exempt: bool,
    /// Issue #3867: what the credit fallback's hook gave: its log line, and
    /// whether the host is on it for want of plan room.
    pub credit_fallback: super::super::settings::credit_fallback_hook::Outcome,
}

impl Seen {
    /// Issue #3736: the live credit login has no room or a move off it is due.
    pub fn leave_due(&self) -> bool {
        self.live_spent || self.move_due
    }

    /// The readings the cycle records in the capacity file, the no-room
    /// marks and `live_room`: `others`, with a swap target taken on no read
    /// made for the swap (issue #2820) recorded as read nothing, so no room
    /// is claimed for it until a cycle reads it with room. The swap record
    /// is written from [`Self::used`] (issues #3702 and #3728).
    pub fn recorded(&self, others: &[(ProfileName, Reading)]) -> Vec<(ProfileName, Reading)> {
        let unread = self.unconfirmed.as_ref().map(|(n, _)| n);
        others
            .iter()
            .map(|(n, r)| {
                (
                    n.clone(),
                    if unread == Some(n) {
                        Reading::Failed
                    } else {
                        *r
                    },
                )
            })
            .collect()
    }

    /// Issue #3728, point 11: the readings the swap record is written from:
    /// `others`, with the reading the swap line shows for a target taken
    /// without a fresh reading (issue #3702, `target_msg::line_reading`), so
    /// the record and the line agree and a move made on a stored reading
    /// records the room it was made for. The probes are the cycle's
    /// (`Measurement::probed`); without them `others` stand.
    pub fn used(
        &self,
        others: &[(ProfileName, Reading)],
        probes: Option<&[(ProfileName, Probed)]>,
    ) -> Vec<(ProfileName, Reading)> {
        let unconfirmed = self.unconfirmed.as_ref().map(|(n, _)| n);
        let probe = |n: &ProfileName| probes?.iter().find(|(p, _)| p == n).map(|(_, p)| p);
        let used = |n: &ProfileName, r: Reading| match probe(n) {
            Some(p) if unconfirmed == Some(n) => super::target_msg::line_reading(self, n, p),
            _ => r,
        };
        others
            .iter()
            .map(|(n, r)| (n.clone(), used(n, *r)))
            .collect()
    }
}

/// The cycle's [`Seen`] for the plan candidates in `probes` and the plan
/// logins `snap` skipped as `no account`; the caller sets the rest.
pub fn build(
    snap: &Snap,
    extra: Extra,
    probes: &[(ProfileName, Probed)],
    week_max: u8,
    now: i64,
) -> Seen {
    let overflow = snap.decision_overflow();
    let is_overflow = |n: &ProfileName| overflow.iter().any(|e| &e.name == n);
    let mut logins = BTreeMap::new();
    for (name, p) in probes.iter().filter(|(n, _)| !is_overflow(n)) {
        let label = extra.labels.get(name).copied();
        let basis = match (extra.substitute(name, p), label) {
            (Some(lg), Some(label)) => Basis::LastGood {
                label,
                reading: lg.reading,
                // A reading dated after `now` (a clock step back) is 0 old.
                age: u64::try_from(now.saturating_sub(lg.at)).unwrap_or(0),
                at: lg.at,
            },
            _ if p.reading != Reading::Failed || p.spend_limit => Basis::Probe,
            (_, Some(label)) => Basis::Unknown(label),
            (_, None) => Basis::Failed,
        };
        let mut m = Measured::new(name.clone(), p);
        m.reading = reading_used(&extra, name, p);
        let fit = fit(&m, week_max);
        logins.insert(name.clone(), Standing { basis, fit });
    }
    // Issue #2910: every plan login the cycle did not read, with the reason the cycle's own
    // `skip:` line gives. Without these a cycle could log `skip: x (directory refused)` and then
    // claim `no profile has capacity` in the same breath, which is the wording the deputy
    // reported on 22 November. `no account` keeps its own basis, which the line already reports
    // as `unknown (identity unavailable)`.
    let reason_of =
        |name: &ProfileName| snap.skips.iter().find(|(s, _)| s == name).map(|(_, k)| *k);
    let unread = snap
        .unmeasured_plan()
        .into_iter()
        .chain(snap.refused_plan());
    for name in unread {
        let basis = match reason_of(&name) {
            Some(Skip::NoAccount) => Basis::IdentityUnavailable,
            Some(k) => Basis::NotRead(k.as_str()),
            None => Basis::NotRead(Skip::Refused.as_str()),
        };
        logins.entry(name).or_insert(Standing {
            basis,
            fit: Err(Unfit::NoReading),
        });
    }
    // Issue #2378: plan logins that need a fresh sign-in, counted apart.
    for name in snap.needs_sign_in_plan() {
        logins.entry(name).or_insert(Standing {
            basis: Basis::NeedsSignIn,
            fit: Err(Unfit::NoReading),
        });
    }
    Seen {
        extra,
        logins,
        week_max,
        ..Seen::default()
    }
}

#[cfg(test)]
#[path = "tests_issue_2910_cycle.rs"]
mod tests_issue_2910_cycle;
#[cfg(test)]
#[path = "tests_issue_2910_deployed.rs"]
mod tests_issue_2910_deployed;
/// The shared fixture of the cycle tests: also used by `target_confirm`'s.
#[cfg(test)]
#[path = "tests_issue_2910_fixture.rs"]
pub(in crate::commands::profile::rotate) mod tests_issue_2910_fixture;
#[cfg(test)]
#[path = "tests_issue_3105_cycle.rs"]
mod tests_issue_3105_cycle;
#[cfg(test)]
#[path = "tests_issue_3368_cycle.rs"]
mod tests_issue_3368_cycle;
#[cfg(test)]
#[path = "tests_issue_3466_cycle.rs"]
mod tests_issue_3466_cycle;
