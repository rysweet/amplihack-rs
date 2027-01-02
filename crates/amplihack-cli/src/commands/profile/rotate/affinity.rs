//! Organisation affinity and session warnings for the rotator (#2136).
//!
//! Selection: [`decide`] restricts the overflow-aware decision with one
//! organisation pool (issue #2910, [`affinity_pool::pool`]), worked out once
//! per decision. Only a confirmed crossing is restricted, and only while the
//! live login has room and its week use is below `--week-at`; an unknown
//! organisation is not one. The issue #2211 outlook, a projected or
//! substituted live figure, is decided here too ([`with_outlook`]): it never
//! makes a confirmed crossing, nor makes one sooner. Issue #3860: the move
//! off a live plan login, spent or due to move, onto a login above
//! `--target-week-max` ([`above_ceiling::last_resort`]) runs on the final
//! verdict of [`decide`], on the live reading as measured. The outlook's decision ([`outlook`])
//! leaves it out, so a projected or substituted figure never makes that move.
//!
//! Warnings: the swap record (`swap.json`) carries `from_org`, `to_org` and
//! `affinity`; `limit-resume` reads that record and adds the warning to the
//! resume it sends. The rotate log and `rotate status` report the same
//! outcome. Nothing here can stop or undo a swap.
use super::super::decide::{Decision, Measured, Reading, Reason, target};
use super::super::fresh::live::{self, Outlook};
use super::super::identify::Account;
use super::super::overflow::{OverflowInput, Verdict, decide_restricted};
use super::Snap;
use crate::commands::profile::auto_switch::kit::now;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::overflow::PLATFORM_TIER;
use amplihack_utils::organisation_affinity::{Candidate, preference_permitted};
use std::path::Path;

// Issue #2910: the one organisation pool of the target rule.
#[path = "affinity_pool.rs"]
pub(in crate::commands::profile::rotate) mod affinity_pool;
// Issue #3860: weekly room above the ceiling off a live plan login.
#[path = "above_ceiling.rs"]
pub(in crate::commands::profile::rotate) mod above_ceiling;

impl Snap {
    /// The live login's organisation, from its trusted identity read. The
    /// swap guard compares that read with the profile's expected record
    /// (`expected::lookup`) before any move, so where a record exists it
    /// agrees with what auto-switch reads; see `organisation.rs`.
    pub fn source_org(&self) -> Option<&str> {
        self.trusted_live
            .as_ref()
            .or(self.ended_owner.as_ref())
            .and_then(Account::org)
    }

    /// `name`'s organisation, from the same trusted reads.
    pub fn org_of(&self, name: &ProfileName) -> Option<&str> {
        self.candidate_accounts
            .iter()
            .find(|(n, _)| n == name)
            .and_then(|(_, a)| a.as_ref())
            .and_then(Account::org)
    }

    /// The organisation-affinity log line for a move from `from` to `to`.
    pub fn affinity_line(&self, from: &ProfileName, to: &ProfileName) -> Option<String> {
        amplihack_utils::organisation_affinity::Affinity::between(
            self.source_org(),
            self.org_of(to),
        )
        .log_line(from.as_str(), to.as_str())
    }
}

/// The overflow-aware decision, restricted by organisation affinity before
/// ranking (issue #2910: one pool, [`affinity_pool::pool`]). `eligible` is
/// each measured candidate's own rule; affinity never makes an ineligible
/// login eligible. A candidate is usable for the pool when the selector,
/// offered only that target, picks it: it qualifies and is not held.
/// `may_cross` says whether the decision may make a confirmed crossing: the
/// live login is an overflow profile, has no room now, has its week use at or
/// above `--week-at` (issue #3368), or its probe failed (then only by the
/// failed-probe swap that `damp` holds).
///
/// Issue #3860: after every other pass, [`above_ceiling::last_resort`] may
/// turn the ALERT off a live plan login that is spent, or due to move and not
/// itself room for the overflow rule, into a move onto the login above
/// `--target-week-max` that ranks first among those with weekly room. `input.live` must be the
/// live reading as measured: [`outlook`] calls [`restricted`] instead.
pub(in super::super) fn decide(
    snap: &Snap,
    input: &OverflowInput<'_>,
    eligible: &[bool],
    may_cross: bool,
    before_fallback: bool,
) -> Verdict {
    // Apply the last-place rule before organisation preference, both off
    // overflow and off plan. The fallback still counts as plan capacity.
    let mut eligible = std::borrow::Cow::Borrowed(eligible);
    if let Some(i) = above_ceiling::defer_fallback(snap, input, &eligible, may_cross) {
        eligible.to_mut()[i] = false;
    }
    let verdict = restricted(snap, input, input.candidates, &eligible, may_cross);
    above_ceiling::last_resort(snap, input, &eligible, may_cross, before_fallback, verdict)
}

/// [`decide`] before the last resort of issue #3860.
fn restricted(
    snap: &Snap,
    input: &OverflowInput<'_>,
    measured: &[Measured],
    eligible: &[bool],
    may_cross: bool,
) -> Verdict {
    let overflow = input.overflow;
    let is_overflow = |n: &ProfileName| overflow.iter().any(|e| &e.name == n);
    // Overflow must pass the existing gate before it can count as an
    // alternative.
    let unrestricted = decide_restricted(input, None);
    let paid_allowed = matches!(&unrestricted.decision,
        Decision::Swap { to, .. } if is_overflow(to));

    let candidates: Vec<Candidate<'_>> = measured
        .iter()
        .zip(eligible)
        .map(|(m, &ok)| {
            let eligible = ok && (paid_allowed || !is_overflow(&m.name));
            let permitted = [m.name.clone()];
            let capacity = eligible
                && matches!(decide_restricted(input, Some(&permitted)).decision,
                    Decision::Swap { ref to, .. } if to == &m.name);
            Candidate {
                org: snap.org_of(&m.name),
                eligible,
                capacity,
                room: false,
            }
        })
        .collect();
    let mut pool = affinity_pool::pool(snap.source_org(), may_cross, &candidates);
    // Issue #3558: a move onto credits passes over the plan logins at or
    // above `--session-at` (#3538; no plan login is below it then), so they
    // do not keep a credit login the pool can reach out of it. Only credit
    // logins: those plan logins still keep the API key unused. With no credit
    // login it can reach, the pool is as before.
    if paid_allowed {
        let credit_login = |n: &ProfileName| {
            overflow
                .iter()
                .any(|e| &e.name == n && e.tier != PLATFORM_TIER)
        };
        let credit: Vec<Candidate<'_>> = (candidates.iter().zip(measured))
            .map(|(c, m)| Candidate {
                capacity: c.capacity && credit_login(&m.name),
                ..*c
            })
            .collect();
        let reach = affinity_pool::pool(snap.source_org(), may_cross, &credit);
        if !reach.is_empty() {
            pool = reach;
        }
    }
    let allowed: Vec<ProfileName> = pool.into_iter().map(|i| measured[i].name.clone()).collect();
    let mut verdict = super::super::target_lifetime::decide(snap, input, &allowed);
    // An upgrade is a preference and never makes a confirmed crossing. Nor
    // does it move onto a login live in another rotator while the live
    // login has room (issue #3157): that login is not left out, and a move
    // the live login needs still takes it when no other has room.
    let live_elsewhere =
        |to: &ProfileName| measured.iter().any(|m| &m.name == to && m.live_elsewhere);
    if let Decision::Swap {
        to,
        reason: Reason::Upgrade,
    } = &verdict.decision
        && (!preference_permitted(snap.source_org(), snap.org_of(to)) || live_elsewhere(to))
    {
        verdict.decision = Decision::Stay;
    }
    // Where affinity changed nothing, the verdict is the unrestricted one,
    // whole: its notes (such as the plan logins that kept work off the API
    // key) describe the full candidate set, not the restricted pool.
    if verdict.decision == unrestricted.decision {
        return unrestricted;
    }
    // Issue #3558: the logins to read again are the ones the move onto
    // credits waits on, which the pool does not change.
    verdict.passed = unrestricted.passed;
    // Issue #3860: a stay on the live login's own room above the ceiling
    // empties the pool; the ALERT keeps that cause for its note.
    verdict.live_kept = unrestricted.live_kept;
    verdict
}

/// Issue #2211: `verdict`, the decision on the reading as measured in
/// `input`, with the live login's outlook `o` applied (`live::with_outlook`).
/// The outlook is decided by [`outlook`] for a measured reading and, since
/// issue #3702, for a failed one; it never makes a confirmed crossing.
///
/// Issue #3601: when the outlook turns the measured verdict into the ALERT,
/// the verdict lists the plan logins whose stored reset has passed
/// ([`Verdict::passed`], from the decision on the outlook's figures), so the
/// cycle reads them again before it alerts, as it does for an ALERT on the
/// measured reading. Issue #4043: with `Outlook::quiet` the measured verdict
/// stands in place of that ALERT, and lists them all the same. Any other stay
/// lists none.
pub(in super::super) fn with_outlook(
    snap: &Snap,
    input: &OverflowInput<'_>,
    verdict: Verdict,
    o: &Outlook,
    measured: &[Measured],
    eligible: &[bool],
) -> Verdict {
    let (s, real) = (input.settings, &input.live.reading);
    let alert_before = verdict.decision == Decision::Alert;
    let figures = o.figures(input.live);
    // Issue #2910: a projected move relieves a login about to run out,
    // so the hold on moves past `--session-at` (D3) does not apply to it.
    // Issue #3702: nor to a move off a live login whose reading is unknown
    // near the line; its failures end the hold (#3728).
    let figured = OverflowInput {
        live: &figures,
        swapped_at: None,
        ..*input
    };
    // Issue #4036: a login with less room than the live one was last seen to
    // have is no target of a move made only for the age of that reading.
    let enough = |c: &Measured| {
        let room = target::fit(c, s.target_week_max);
        o.floor == 0 || room.is_ok_and(|r| u16::from(r) >= o.floor)
    };
    let pairs = measured.iter().zip(eligible);
    let mut eligible: Vec<bool> = pairs.map(|(c, e)| *e && enough(c)).collect();
    // The next cycle judges the live login as measured, so a forecast moves
    // onto no fallback that would then hand the work straight back.
    if let Some(i) = above_ceiling::defer_fallback(snap, input, &eligible, false) {
        eligible[i] = false;
    }
    let (on_outlook, passed) = outlook(snap, &figured, measured, &eligible);
    // A failed reading's ALERT is the failed-probe rules' own; the outlook
    // lists no logins to read again for it.
    let passed = if *real == Reading::Failed {
        Vec::new()
    } else {
        passed
    };
    let v = live::with_outlook(verdict.clone(), on_outlook, o.basis, s, real);
    if v.decision != Decision::Alert {
        return v;
    }
    let v = if o.quiet { verdict } else { v }; // Issue #4043.
    if alert_before {
        v
    } else {
        Verdict { passed, ..v }
    }
}

/// Issue #2211: the decision on the outlook of a live plan login, for
/// `live::with_outlook`: a threshold swap, the
/// ALERT, or a stay. `input.live` holds the outlook's figures (a projected
/// or substituted session use).
///
/// The outlook matters only when that reading is below both thresholds
/// (`with_outlook` keeps the measured verdict otherwise). The live login
/// then has room, so the outlook's pool never holds a confirmed crossing: a
/// forecast does not make the relief necessary. A same-organisation login
/// with capacity on the outlook is taken first, then an unresolved one.
///
/// - A threshold swap under affinity: that swap.
/// - None, but one without affinity: only a confirmed crossing has
///   capacity. A stay, not the no-capacity ALERT: there is capacity, in
///   another organisation, and the reading as measured crosses to it once
///   it has no room.
/// - None either way: the ALERT, or its stay note when eligible logins exist.
///   No login qualifies on the outlook, and the overflow moves never run on
///   an outlook.
///
/// With the ALERT it returns the plan logins whose stored reset has passed,
/// as the decision on the outlook's figures lists them (issue #3601); with
/// a swap or a stay, none.
///
/// Issue #3860: the decision here is [`restricted`], without the last resort
/// above `--target-week-max`. That move is for a live login spent or past a
/// threshold as measured. A projected session is clamped to 100% (`live::projected`) and a
/// substituted one may be 100%, which reads as no room, so the last resort on
/// these figures would move work off a live login that still has room onto a
/// login near the end of its week. A live login spent or past a threshold as
/// measured already took the last resort in the measured verdict, which `live::with_outlook`
/// keeps.
fn outlook(
    snap: &Snap,
    input: &OverflowInput<'_>,
    measured: &[Measured],
    eligible: &[bool],
) -> (Decision, Vec<ProfileName>) {
    let threshold = |d: &Decision| {
        matches!(
            d,
            Decision::Swap {
                reason: Reason::Threshold,
                ..
            }
        )
    };
    let v = restricted(snap, input, measured, eligible, false);
    if threshold(&v.decision) {
        (v.decision, Vec::new())
    } else if threshold(&decide_restricted(input, None).decision) {
        (Decision::Stay, Vec::new())
    } else {
        (Decision::Alert, v.passed)
    }
}

/// `rotate status`: the last swap's organisation outcome, from the swap
/// record. Nothing else records it; the rotate log keeps the history.
pub(in super::super) fn print_status(root: &Path) {
    if let Some(record) = amplihack_utils::rotator_status::swap_record::read_swap(root, now())
        && let Some(warning) = record.affinity.and_then(|a| a.warning())
    {
        println!("last swap: {warning}");
    }
}
