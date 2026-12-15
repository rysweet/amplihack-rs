//! The pre-swap confirmation step (issue #2910, D6): for a stale target a
//! decision chose, whether it is read again, accepted without a fresh
//! reading, or rejected so that the decision runs again and reaches the
//! next-ranked login. Even a fresh target is confirmed once. Pure: the
//! freshness gate (`fresh::settle`) gathers the facts,
//! makes any read and writes the lines.
//!
//! A target is swapped to only on a fresh reading (issue #3105, which
//! withdraws #2910's D7): a target whose probe failed, or whose confirming
//! read fails, comes back unknown or is older than a reading already held,
//! is rejected. The one exception is issue #2820's, widened by issue #3691:
//! when the swap is due ([`Facts::swap_due`]: the live login has a standing
//! recorded block, or the decision moves it at its threshold or on its
//! projection), staying on it is not better than moving, so a target with a
//! recent reading
//! ([`Facts::recent`]) is accepted on that reading without a fresh one,
//! provided a per-model week of its current week is known
//! ([`Facts::model_known`], issue #3347), or a reading the rotator made of it
//! reported none (issue #3707; for a target whose read in the cycle failed,
//! the watch's kept reading, issue #3724), and none reaches `--week-at`
//! ([`Facts::model_full`]). A target with no known per-model week is
//! unknown, as any other unknown read is, so a used-up model week the
//! rotator never saw cannot be swapped onto. Issue #3691 replaces the #3105
//! stay of a full live login with no block (issue #3130): that swap is due
//! too. A swap that is not due (an upgrade, a plan-room move, a failed-probe
//! or overflow move) gets no such acceptance unless one test call on the
//! target in the cycle is accepted (issue #3728, widened by issue #3734,
//! below).
//!
//! The exception is not this module's invention. The 23 November report on
//! #2820 asks for it ("when the live login is spend-blocked, staying on it
//! is never better than moving to any measured login"), and point 3 of the
//! owner's brief for the fix restates it for a spend- or usage-blocked live
//! login. "Rotate confirmation" in docs/reference/profile-command.md quotes
//! it and sets out how it is narrower than the D7 rule #3105 withdrew.
//!
//! | The stale target | Step |
//! |------------------|------|
//! | its probe failed this cycle, swap due, its reading recent | [`Step::AcceptUnconfirmed`] |
//! | its probe was refused this cycle, swap due or its test call accepted, its reading on record | [`Step::AcceptUnconfirmed`] |
//! | a read of the cycle was refused, swap due or its test call accepted, its reading on record | [`Step::AcceptStale`] ([`Limit::Refused`]) |
//! | a read of the cycle was refused | [`Step::NotTried`] ([`Limit::Refused`]) |
//! | this cycle's re-reads are used up, swap due, its reading recent | [`Step::AcceptStale`] ([`Limit::Count`]) |
//! | this cycle's re-reads are used up | [`Step::NotTried`] ([`Limit::Count`]) |
//! | its probe failed this cycle | [`Step::Reject`] ([`Why::Unknown`], or [`Why::Unfit`] with no label) |
//! | the cycle can read no more, swap due, its reading recent | [`Step::AcceptStale`] ([`Limit::Time`]) |
//! | the cycle can read no more | [`Step::NotTried`] ([`Limit::Time`]) |
//! | it can be read | [`Step::ReadAgain`] |
//!
//! Issue #3734: a refused read is not a reading. When the target's read
//! answered HTTP 429 ([`answered_429`]: the labels of [`refused_read`], or a
//! read held under the login's own saved retry deadline), the target is
//! judged on the reading the decision used, its last good reading, under
//! the same data guards: that reading is recent, a per-model week is known,
//! none reaches `--week-at`, and it shows no more use than the live login's
//! ([`Facts::on_record`]). On a due swap it is taken on that reading. On a
//! swap that is not due, the gate first makes one test call on it
//! (`fresh_post_reset::with_call`), and only an accepted call lets it be
//! taken ([`Facts::swap_due`]). A call that cannot be made leaves it unknown,
//! as for any target whose read failed. A call that is not accepted leaves it
//! unknown and counts as the gate's attempt (`fresh.rs`), so the cycle stays
//! rather than try the next candidate unread. Once any usage read of
//! the cycle was refused ([`Facts::refused`]), the gate reads no target
//! again in that cycle: a target it would have read is taken on the reading
//! it holds under the same guards and the same call
//! ([`Step::AcceptStale`] with [`Limit::Refused`]), or is unknown for the
//! cycle ([`Step::NotTried`] with [`Limit::Refused`]). The live login is
//! never decided here: it is never a target.
//!
//! Which target is chosen is the decision's, unchanged (issue #3105): a
//! login with a standing block is never eligible, and a reading older than
//! one already held is never ranked, so neither can be accepted here. The
//! acceptance adds no read, cap, count or timer.
//!
//! A probe that failed this cycle is never read again in it: there is
//! nothing to read, only to decide. A rejection made without a read counts
//! against the cap of [`MAX_REREADS_PER_CYCLE`], so a cycle writes at most
//! three such `reject:` lines (E5). An acceptance without a fresh reading
//! makes no read and writes no `reject:` line, so the cap does not bound it.
//! No retry loop, backoff or timer is added: the gate's existing cap and
//! shared time budget bound the step.

use super::super::fresh::MAX_REREADS_PER_CYCLE;
use super::super::measure::ProbeLabel;
use super::target::Unfit;

/// What the gate knows about the chosen target, whose reading is stale by
/// `fresh::stale` (no reading time, too old, older than the live reading, or
/// not after a damped swap).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Facts {
    /// Its probe failed in this cycle (failed and not carried from an
    /// earlier cycle). A read still running does not count (issue #3691):
    /// the gate joins it, or reads the target again.
    pub failed_now: bool,
    /// Re-reads made, and rejections made without a read, in this cycle.
    pub attempts: usize,
    /// The gate's shared time budget still has time for a read.
    pub can_read: bool,
    /// Issue #3691 (#2820): the swap is due (`fresh::due`): the live login
    /// has a standing recorded block (`target::standing_block`, or the API
    /// key's block), or the decision is a threshold or projected swap.
    /// Issues #3728 and #3734: or one test call on the target in this cycle
    /// was accepted (`fresh_post_reset::with_call`).
    pub swap_due: bool,
    /// A model week in the target's probe or stored reading reaches
    /// `--week-at`. Such a target cannot use the due-swap recovery
    /// exception.
    pub model_full: bool,
    /// Issue #3347: a per-model week of the target's current week is known,
    /// from its probe or its stored reading (`fresh_reread::model_weeks`).
    /// Issue #3707: so is the absence of one, when a reading the rotator made
    /// of the target reported no per-model week. Issue #3724: for a target
    /// whose read in this cycle failed, that reading may be the watch's kept
    /// one, when it was taken no earlier than the reading the decision used.
    /// Without either, a used-up
    /// model week may be unseen, so the target cannot use the due-swap
    /// recovery exception either.
    pub model_known: bool,
    /// The label of the target's probe, when it was unknown.
    pub label: Option<ProbeLabel>,
    /// Issue #2820: the reading the decision used for the target has a time
    /// (`fresh_reread::taken_at`), at most `LAST_GOOD_MAX_AGE_SECS` old, and
    /// later than when the target was last left or damped
    /// (`fresh_reread::recent`).
    pub recent: bool,
    /// Issue #3724: the reading the decision used for the target shows more
    /// session or week use than the live login's reading, and the live
    /// login has no standing recorded block (`fresh_reread::above_live`).
    /// Such a target cannot use the due-swap recovery exception: a move
    /// onto it on an old reading may leave less room than staying.
    pub above_live: bool,
    /// Issue #3734: a usage read made in this cycle, of any login, was
    /// refused by the endpoint ([`refused_read`]). The gate then makes no
    /// further read in the cycle.
    pub refused: bool,
}

/// Issue #3734: whether `label` says the usage endpoint refused the read:
/// HTTP 429, a 429 whose retry deadline could not be saved, or a login a
/// watch cycle's walk did not reach after a 429 (`walk_end::refusal`). A
/// read declined under the login's own saved deadline
/// ([`ProbeLabel::RetryHeld`]) sent no request and is not one.
pub fn refused_read(label: ProbeLabel) -> bool {
    matches!(
        label,
        ProbeLabel::Http429 | ProbeLabel::RetryNotSaved | ProbeLabel::NotReadRefused
    )
}

/// Issue #3734: whether `label` says the target has no reading because of a
/// 429: a [`refused_read`], or a read held under the login's own saved retry
/// deadline ([`ProbeLabel::RetryHeld`]), which follows an earlier 429. The
/// held read sent no request, so it does not mark the cycle as refused
/// (`Extra::refused`), but the target is judged on its last good reading as
/// a refused one is.
pub fn answered_429(label: ProbeLabel) -> bool {
    refused_read(label) || label == ProbeLabel::RetryHeld
}

impl Facts {
    /// Issue #3734: the reading the decision used may stand for the target
    /// without a fresh one: it is recent, a per-model week is known with none
    /// at `--week-at`, and it shows no more use than the live login's. These
    /// are the data guards of [`may_take_unread`](Self::may_take_unread)
    /// without its due swap.
    pub fn on_record(&self) -> bool {
        self.recent && self.model_known && !self.model_full && !self.above_live
    }

    /// Issue #2820: the target may be taken on the reading the decision
    /// used, without a fresh one: the swap is due (issue #3691) or a test
    /// call on it was accepted (issues #3728 and #3734), that
    /// reading is recent, a per-model week is known with none at
    /// `--week-at` (issue #3347), and that reading shows no more use than
    /// the live login's (issue #3724).
    fn may_take_unread(&self) -> bool {
        self.swap_due && self.on_record()
    }

    /// Issue #3734: the step for a target the gate would read after a read
    /// of the cycle was refused: no read is made, and the target is taken
    /// only as [`may_take_unread`](Self::may_take_unread) allows.
    fn after_refusal(&self) -> Option<Step> {
        (self.refused && !self.failed_now).then(|| {
            if self.may_take_unread() {
                Step::AcceptStale(Limit::Refused)
            } else {
                Step::NotTried(Limit::Refused)
            }
        })
    }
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
    /// Issue #3734: a usage read of the cycle was refused (HTTP 429), so
    /// the cycle makes no further read.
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

/// What the gate does with the chosen target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Issue #2820: its probe failed while the swap is due, and
    /// the reading the decision used (its last good one) is recent: swap on
    /// that reading, without a fresh one, and say so on the swap line.
    AcceptUnconfirmed(ProbeLabel),
    /// Issue #2820: the gate stopped short of reading the target again (the
    /// limit) while the swap is due, and its reading is recent:
    /// swap on that reading, without a fresh one, and say so.
    AcceptStale(Limit),
    /// Read it again and decide on the new reading.
    ReadAgain,
    /// Reject it and decide again without it.
    Reject(Why),
    /// Make it unknown for this cycle without a read.
    NotTried(Limit),
}

/// Why a swap target was accepted without a fresh reading, and how old the
/// reading the decision used was when it was accepted (`age`, seconds;
/// issue #3691). In memory only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unconfirmed {
    /// Its reading is unknown, with the probe's label.
    Unknown { label: ProbeLabel, age: u64 },
    /// The gate stopped short of reading it (`limit`).
    NotTried { limit: Limit, age: u64 },
}

impl Unconfirmed {
    /// Issue #3734: whether it was accepted because a read was refused, so
    /// a later gate of the cycle may accept it again on a swap that is not
    /// due.
    pub fn refusal(&self) -> bool {
        match self {
            Self::Unknown { label, .. } => answered_429(*label),
            Self::NotTried { limit, .. } => *limit == Limit::Refused,
        }
    }

    /// The probe's label, for an unknown reading only.
    pub fn label(&self) -> Option<ProbeLabel> {
        match self {
            Self::Unknown { label, .. } => Some(*label),
            Self::NotTried { .. } => None,
        }
    }

    /// The text in ` unconfirmed (<text>)` on the swap line: the label or
    /// the limit, then `, reading <n>s old`.
    pub fn text(&self) -> String {
        let (why, age) = match self {
            Self::Unknown { label, age } => (label.as_str().to_string(), age),
            Self::NotTried { limit, age } => (
                match limit {
                    Limit::Confirmation => "confirmation limit 1".to_string(),
                    Limit::Count => format!("re-read limit {MAX_REREADS_PER_CYCLE}"),
                    Limit::Time => "time limit".to_string(),
                    Limit::Refused => ProbeLabel::NotReadRefused.as_str().to_string(),
                },
                age,
            ),
        };
        format!("{why}, reading {age}s old")
    }
}

/// The step for one stale chosen target (D6, issue #3105, issue #2820).
pub fn next(f: &Facts) -> Step {
    // Issue #2820, before the cap: this acceptance reads nothing, so there
    // is nothing for the cap to bound.
    if f.failed_now
        && f.may_take_unread()
        && let Some(label) = f.label
    {
        return Step::AcceptUnconfirmed(label);
    }
    if let Some(step) = f.after_refusal() {
        return step;
    }
    if f.attempts >= MAX_REREADS_PER_CYCLE {
        return stopped_short(f, Limit::Count);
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
        return stopped_short(f, Limit::Time);
    }
    Step::ReadAgain
}

/// The decision has already used its single target confirmation probe.
/// Only due-swap recovery can accept an alternative on recent figures.
pub fn confirmation_spent(f: &Facts) -> Step {
    f.after_refusal()
        .unwrap_or_else(|| stopped_short(f, Limit::Confirmation))
}

/// The step when the gate stops short of a read at `limit` (issue #2820):
/// accepted on its reading when the swap is due and the reading
/// is recent, else unknown for the cycle as before.
fn stopped_short(f: &Facts, limit: Limit) -> Step {
    if f.may_take_unread() {
        Step::AcceptStale(limit)
    } else {
        Step::NotTried(limit)
    }
}

/// The step for a target whose confirming re-read came back unknown with
/// `label`: accepted on the reading the decision used when the swap is due
/// and that reading is recent (issues #2820 and #3691), or a test call on
/// the target was accepted (issues #3728 and #3734), else rejected
/// (issue #3105). A re-read older than one already held is always rejected
/// by the gate before this is asked.
pub fn after_unknown(label: ProbeLabel, f: &Facts) -> Step {
    if f.may_take_unread() {
        Step::AcceptUnconfirmed(label)
    } else {
        Step::Reject(Why::Unknown(label))
    }
}

#[cfg(test)]
#[path = "tests_issue_2910_unknown.rs"]
mod tests_issue_2910_unknown;
