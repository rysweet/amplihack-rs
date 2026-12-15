//! The pre-swap confirmation step (issue #2910, D6): for a target a decision
//! chose, whether it is read again, or rejected so that the decision runs
//! again and reaches the next-ranked login. Even a fresh target is confirmed
//! once. Pure: the freshness gate (`fresh::settle`) gathers the facts, makes
//! any read and writes the lines.
//!
//! A target is swapped to only on a successful confirming read made for it
//! in this cycle, or when it is already confirmed by such a read (issue
//! #3105, which withdraws #2910's D7; issue #3848). A probe of the cycle
//! that succeeded ranks the login but does not confirm it. A target whose
//! probe failed in this cycle, or whose confirming read answers HTTP 429,
//! fails, comes back unknown or is older than a reading already held, is
//! rejected. A target the gate stops short of reading (the cycle's re-reads
//! or its time are used up, or the decision has already used its one
//! confirmation) is unknown for the cycle, which is a stay unless another
//! candidate is already confirmed by a read in the cycle.
//!
//! Issue #3848 withdraws the due-swap exception of issues #2820, #3691,
//! #3707, #3724 and #3725, which took such a target on the stored reading
//! the decision used when the live login was at its threshold or blocked.
//! That stored reading may predate use of the login by another host, so a
//! move on it can land on a login that is already spent. The ranking rule
//! (a last good reading standing in for a failed probe, #2910 and #3734) is
//! unchanged: it orders candidates, and the swap target is still read.
//!
//! | The chosen target | Step |
//! |-------------------|------|
//! | this cycle's re-reads are used up | [`Step::NotTried`] ([`Limit::Count`]) |
//! | its probe failed this cycle | [`Step::Reject`] ([`Why::Unknown`], or [`Why::Unfit`] with no label) |
//! | the cycle can read no more | [`Step::NotTried`] ([`Limit::Time`]) |
//! | it can be read | [`Step::ReadAgain`] |
//!
//! A probe that failed this cycle is never read again in it: there is
//! nothing to read, only to decide. A rejection made without a read neither
//! counts against the cap of [`MAX_REREADS_PER_CYCLE`], which counts reads
//! made, nor uses the decision's one confirmation, so the next candidate
//! keeps its confirming read (issue #3848). Such rejections are bounded by
//! the candidates: none is rejected twice in a cycle. [`confirmation_spent`]
//! applies once a read has been made. No retry loop, backoff or timer is
//! added: the gate's existing cap and shared time budget bound the step.

use super::super::fresh::MAX_REREADS_PER_CYCLE;
use super::super::measure::ProbeLabel;
use super::target::Unfit;

/// What the gate knows about the chosen target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Facts {
    /// Its probe failed in this cycle (failed and not carried from an
    /// earlier cycle). A read still running does not count (issue #3691):
    /// the gate joins it, or reads the target again.
    pub failed_now: bool,
    /// Re-reads made in this cycle; a rejection without a read is not one.
    pub attempts: usize,
    /// The gate's shared time budget still has time for a read.
    pub can_read: bool,
    /// The label of the target's probe, when it was unknown.
    pub label: Option<ProbeLabel>,
}

/// Why the gate stopped short of a candidate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Limit {
    /// The decision already used its one target confirmation probe.
    Confirmation,
    /// The cycle's re-reads are used up.
    Count,
    /// The gate's time budget is spent.
    Time,
}

/// Why a candidate was rejected at confirmation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// A model's week is at or above the swap threshold.
    ModelWeek(u8),
    /// Its reading is unknown.
    Unknown(ProbeLabel),
    /// Its fresh reading makes it ineligible.
    Unfit(Unfit),
    /// Its confirming read is this many seconds older than a reading already
    /// held for it (issue #3105).
    Older(u64),
}

/// What the gate does with the chosen target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Read it again and decide on the new reading.
    ReadAgain,
    /// Reject it and decide again without it.
    Reject(Why),
    /// Make it unknown for this cycle without a read.
    NotTried(Limit),
}

/// The step for one chosen target (D6, issue #3105, issue #3848).
pub fn next(f: &Facts) -> Step {
    if f.attempts >= MAX_REREADS_PER_CYCLE {
        return Step::NotTried(Limit::Count);
    }
    if f.failed_now {
        return Step::Reject(match f.label {
            Some(label) => Why::Unknown(label),
            // A failed probe with no label has no last good reading, so it
            // never ranks; should one be chosen, it has nothing to stand on.
            None => Why::Unfit(Unfit::NoReading),
        });
    }
    if !f.can_read {
        return Step::NotTried(Limit::Time);
    }
    Step::ReadAgain
}

/// The decision has already used its single target confirmation probe: the
/// next target is unknown for the cycle.
pub fn confirmation_spent(_f: &Facts) -> Step {
    Step::NotTried(Limit::Confirmation)
}

#[cfg(test)]
#[path = "tests_issue_2910_unknown.rs"]
mod tests_issue_2910_unknown;
