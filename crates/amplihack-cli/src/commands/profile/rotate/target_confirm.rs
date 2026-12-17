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
//! rejected. A target the gate stops short of reading (its time is used
//! up, or the decision has already used its one confirmation) is unknown
//! for the cycle, which is a stay unless another candidate is already
//! confirmed by a read in the cycle.
//!
//! Issue #3848 narrows the due-swap exception of issues #2820, #3691,
//! #3707, #3724 and #3725 to a live login that cannot run: a target is not
//! taken on the stored reading the decision used when the live login is
//! only at its threshold. That stored reading may predate use of the login
//! by another host, so a move on it can land on a login that is already
//! spent. The ranking rule (a last good reading standing in for a failed
//! probe, #2910 and #3734) is unchanged: it orders candidates, and the swap
//! target is still read.
//!
//! A live login that cannot run keeps the #2820 rule, by the maintainer's
//! ruling on #3848: it has a standing recorded block, or its reading shows
//! a window at 100% (`cannot_run` in `target_due.rs`), and it is not a
//! credit login. There a stay is a certain stop. When the gate ends with no
//! move, or only the credit fallback's, and a candidate was rejected because
//! its read failed, answered 429 or ran out of time, or was left unread at
//! the one confirmation, the move onto the best such candidate, the first
//! the decision chose, goes ahead on the recent reading the decision used
//! (`fresh_unconfirmed.rs`). The swap line says it is [`Unconfirmed`], and
//! the cycle records that login as read nothing, so no room is claimed for
//! it. No read is added for this.
//!
//! | The chosen target | Step |
//! |-------------------|------|
//! | its probe failed this cycle | [`Step::Reject`] ([`Why::Unknown`], or [`Why::Unfit`] with no label) |
//! | the live login has to be left after its own 429 | [`Step::NotTried`] ([`Limit::Refused`]) |
//! | the cycle can read no more | [`Step::NotTried`] ([`Limit::Time`]) |
//! | it can be read | [`Step::ReadAgain`] |
//!
//! A probe that failed this cycle is never read again in it: there is
//! nothing to read, only to decide. A rejection made without a read does
//! not use the decision's one confirmation, so the next candidate keeps its
//! confirming read (issue #3848). Such rejections are bounded by the
//! candidates: none is rejected twice in a cycle. [`confirmation_spent`]
//! applies once a read has been made. No retry loop, backoff or timer is
//! added: the one confirmation and the shared time budget bound the step.
//!
//! Issue #3734: a refused read is not a reading. Issue #3962: a 429 is one
//! login's own, so a 429 on another login's read no longer stops the gate's
//! reads. A target whose own probe answered 429 in the cycle is rejected
//! without a read, as any failed probe is.
//!
//! Issue #3962, with #3943: a live login whose read answered 429 and that
//! has to be left (`Seen::live_exempt`: a swap due on the outlook from its
//! last good reading, or a #3879 exemption) is left with no read of the
//! target ([`Facts::leave`]): the target is unknown for the cycle
//! ([`Step::NotTried`] with [`Limit::Refused`]), and the move on the
//! reading the decision used is the #2820 move above. The live login is
//! never decided here: it is never a target.

use super::super::measure::ProbeLabel;
use super::target::Unfit;
use crate::commands::profile::name::ProfileName;

/// What the gate knows about the chosen target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Facts {
    /// Its probe failed in this cycle (failed and not carried from an
    /// earlier cycle). A read still running does not count (issue #3691):
    /// the gate joins it, or reads the target again.
    pub failed_now: bool,
    /// The gate's shared time budget still has time for a read.
    pub can_read: bool,
    /// The label of the target's probe, when it was unknown.
    pub label: Option<ProbeLabel>,
    /// Issues #3962 and #3943: the live login answered 429 and has to be
    /// left (`Seen::live_exempt`). The gate reads no target; the move goes
    /// ahead unconfirmed on the reading the decision used.
    pub leave: bool,
}

/// Issue #3734: whether `label` says the usage endpoint refused the read:
/// HTTP 429, a 429 whose retry deadline could not be saved, or a target the
/// gate did not read after the live login's 429 ([`Limit::Refused`]). A
/// read declined under the login's own saved deadline
/// ([`ProbeLabel::RetryHeld`]) sent no request and is not one.
pub fn refused_read(label: ProbeLabel) -> bool {
    matches!(
        label,
        ProbeLabel::Http429
            | ProbeLabel::RetryNotSaved
            | ProbeLabel::NotReadRefused
            | ProbeLabel::NotConfirmed
    )
}

/// Why the gate stopped short of a candidate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Limit {
    /// The decision already used its one target confirmation probe.
    Confirmation,
    /// The gate's time budget is spent.
    Time,
    /// Issues #3962 and #3943: the live login answered HTTP 429 and has to
    /// be left, so the target is not read.
    Refused,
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

/// Issue #3962: why the gate made no confirming read of a target
/// ([`Limit::Refused`]).
pub const NO_CONFIRMING_READ: &str =
    "no confirming read: the live login answered HTTP 429 and is being left";

/// Issue #2820, kept for a live login that cannot run (#3848 ruling): why
/// a swap target was taken on the reading the decision used, with no
/// candidate confirmed, and how old that reading was (`age`, seconds). In
/// memory only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unconfirmed {
    /// Its read failed or answered 429, with the probe's label.
    Unknown { label: ProbeLabel, age: u64 },
    /// The gate stopped short of reading it (`limit`).
    NotTried { limit: Limit, age: u64 },
}

impl Unconfirmed {
    /// The text in ` unconfirmed (<text>)` on the swap line: the label or
    /// the limit, then `, reading <n>s old`.
    pub fn text(&self) -> String {
        let (why, age) = match self {
            Self::Unknown { label, age } => (label.as_str().to_string(), age),
            Self::NotTried { limit, age } => (
                match limit {
                    Limit::Confirmation => "confirmation limit 1".to_string(),
                    Limit::Time => "time limit".to_string(),
                    Limit::Refused => NO_CONFIRMING_READ.to_string(),
                },
                age,
            ),
        };
        format!("{why}, reading {age}s old")
    }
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
    if f.failed_now {
        return Step::Reject(match f.label {
            Some(label) => Why::Unknown(label),
            // A failed probe with no label has no last good reading, so it
            // never ranks; should one be chosen, it has nothing to stand on.
            None => Why::Unfit(Unfit::NoReading),
        });
    }
    if f.leave {
        return Step::NotTried(Limit::Refused);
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

impl super::target_seen::Extra {
    /// Issue #3734: a usage read of the cycle was refused ([`refused_read`]).
    /// Issue #3962: it no longer stops other reads; it holds a move onto an
    /// unread credit login (`fresh_credit::hold_unread`) and lets a blocked
    /// live credit login take the unconfirmed move. In memory only.
    pub fn refused(&self) -> bool {
        self.live_label.is_some_and(refused_read) || self.refusals().next().is_some()
    }

    /// The logins whose read in the cycle was refused, with the label. A
    /// move restored on a refused read (`unconfirmed`) counts, so neither a
    /// restore nor a discarded pass loses the refusal (round 6, 26 and 27).
    pub fn refusals(&self) -> impl Iterator<Item = (&ProfileName, ProbeLabel)> {
        let labels = self.labels.iter().map(|(n, l)| (n, *l));
        let kept = self.unconfirmed.iter().filter_map(|(n, u)| match *u {
            Unconfirmed::Unknown { label, .. } => Some((n, label)),
            Unconfirmed::NotTried {
                limit: Limit::Refused,
                ..
            } => Some((n, ProbeLabel::NotConfirmed)),
            Unconfirmed::NotTried { .. } => None,
        });
        labels.chain(kept).filter(|(_, l)| refused_read(*l))
    }
}
