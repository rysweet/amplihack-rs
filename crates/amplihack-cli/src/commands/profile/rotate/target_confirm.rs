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
//! rejected, and the next candidate is read (issue #4026). A target the gate
//! stops short of reading (its time is used up, or the decision's one
//! confirmation has answered) is unknown for the cycle, which is a stay
//! unless another candidate is already confirmed by a read in the cycle.
//! Issue #4103: when that one confirmation has answered and an unread login
//! then ranks first, the decision runs once more with the confirmed logins
//! before the others (`target::order`), and takes one that still qualifies.
//! A move that is only an improvement stays a stay.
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
//! ruling on #3848: it met a limit this cycle (#3997), or its reading shows
//! a window at 100% (`cannot_run` in `target_due.rs`), and it is not a
//! credit login. There a stay is a certain stop. The gate reads candidates
//! on past the one confirmation. When it ends with no move, or only the
//! credit fallback's, and a candidate was rejected because its read failed,
//! answered 429, gave older fallback text or ran out of time, the move onto the one of them with the
//! most recent good reading goes ahead on that reading
//! (`fresh_unconfirmed.rs`), with two exceptions. Issue #3965: when another
//! candidate's read answered in the cycle and that candidate's own did not,
//! no such move is made, and the credit fallback, the stay or the ALERT the
//! cycle gives stands. And when the live login is left only for the age of
//! its own reading, with no sign-in ending within the margin, a candidate
//! whose reading is no newer than its own is not moved onto. The swap line
//! says the move is [`Unconfirmed`], and the cycle records that login as
//! read nothing, so no room is claimed for it.
//!
//! | The chosen target | Step |
//! |-------------------|------|
//! | its probe failed this cycle | [`Step::Reject`] ([`Why::Unknown`], or [`Why::Unfit`] with no label) |
//! | the cycle can read no more | [`Step::NotTried`] ([`Limit::Time`]) |
//! | it can be read | [`Step::ReadAgain`] |
//!
//! A probe that failed this cycle is never read again in it: there is
//! nothing to read, only to decide. A rejection made without a read does
//! not use the decision's one confirmation, so the next candidate keeps its
//! confirming read (issue #3848), and nor does a read that failed (issue
//! #4026). Such rejections are bounded by the
//! candidates: none is rejected twice in a cycle. [`confirmation_spent`]
//! applies once a read has answered. No retry loop, backoff or timer is
//! added: the one confirmation and the shared time budget bound the step.
//!
//! Issue #3734: a refused read is not a reading. Issue #3962: a 429 is one
//! login's own, so a 429 on another login's read no longer stops the gate's
//! reads. A target whose own probe answered 429 in the cycle is rejected
//! without a read, as any failed probe is.
//!
//! Issue #3962, with #3943: a live login that has to be left or cannot run
//! takes a target this cycle has read, or reads it now, and the one
//! confirmation does not stop the gate there (`fresh::settle`): when a read
//! shows no room or fails, the next candidate is read, each at most once and
//! within the time limit. The live login is never decided here: it is never
//! a target.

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
}

/// Issue #3734: whether `label` says the usage endpoint refused the read:
/// HTTP 429, a 429 whose retry deadline could not be saved, or a login a
/// watch cycle's walk did not reach after the live login's 429. A
/// read declined under the login's own saved deadline
/// ([`ProbeLabel::RetryHeld`]) sent no request and is not one.
pub fn refused_read(label: ProbeLabel) -> bool {
    matches!(
        label,
        ProbeLabel::Http429 | ProbeLabel::RetryNotSaved | ProbeLabel::NotReadRefused
    )
}

/// Why the gate stopped short of a candidate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Limit {
    /// The decision's one target confirmation has answered.
    Confirmation,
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
    /// The fallback figures predate the held reading by an unknown amount.
    OlderText,
}

/// Issue #2820, kept for a live login that cannot run (#3848 ruling): why
/// a swap target was taken on the reading the decision used, with no
/// candidate confirmed, and how old that reading was (`age`, seconds). In
/// memory only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unconfirmed {
    /// Its read failed or answered 429, with the probe's label.
    Unknown { label: ProbeLabel, age: u64 },
    /// Its fallback text was older than the reading held for it, which says
    /// as little about the login as a failed read (issue #4167).
    OlderText { age: u64 },
    /// The gate's time limit left it unread. Issue #3962: a live login
    /// that cannot run reads on past the one confirmation, so the time limit
    /// is the only one that leaves a target unread for this move.
    TimeLimit { age: u64 },
}

impl Unconfirmed {
    /// The reason for a candidate rejected with `why`, whose held reading is
    /// `age` seconds old. `None` when that rejection leaves no last resort.
    pub fn rejected(why: Why, age: u64) -> Option<Self> {
        match why {
            Why::Unknown(label) => Some(Self::Unknown { label, age }),
            Why::OlderText => Some(Self::OlderText { age }),
            Why::ModelWeek(_) | Why::Unfit(_) | Why::Older(_) => None,
        }
    }

    /// The text in ` unconfirmed (<text>)` on the swap line: the label,
    /// `old text` or `time limit`, then `, reading <n>s old`.
    pub fn text(&self) -> String {
        let (why, age) = match self {
            Self::Unknown { label, age } => (label.as_str(), age),
            Self::OlderText { age } => ("old text", age),
            Self::TimeLimit { age } => ("time limit", age),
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
    if !f.can_read {
        return Step::NotTried(Limit::Time);
    }
    Step::ReadAgain
}

/// The decision's single target confirmation has already answered: the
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
    /// unread credit login (`fresh_credit::hold_unread`) and lets a spent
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
            Unconfirmed::OlderText { .. } | Unconfirmed::TimeLimit { .. } => None,
        });
        labels.chain(kept).filter(|(_, l)| refused_read(*l))
    }
}
