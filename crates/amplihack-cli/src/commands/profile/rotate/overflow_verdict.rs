//! The overflow policy's output types, split from [`super`] for its line
//! budget: the cycle's overflow [`Tag`], why a plan login keeps a marked
//! overflow profile unused ([`Hold`]), and the [`Verdict`].

use super::super::decide::Decision;
use crate::commands::profile::name::ProfileName;

/// What a cycle records about overflow in `last_cycle.overflow`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tag {
    /// Moved onto an overflow profile.
    In,
    /// Moved off an overflow profile.
    Out,
    /// Stayed on an overflow profile.
    On,
}

impl Tag {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::In => "in",
            Self::Out => "out",
            Self::On => "on",
        }
    }

    /// The live login runs on an overflow profile after this cycle.
    pub fn on_overflow(tag: Option<Self>) -> bool {
        matches!(tag, Some(Self::In | Self::On))
    }
}

/// Why a plan login keeps a marked overflow profile unused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hold {
    /// It is a usable target now (`target::fit` accepts it).
    Target,
    /// It regains capacity within `--overflow-wait`: a reset after now (a
    /// reset that has passed is [`Self::NotMeasured`], issue #3558).
    ResetsInWait,
    /// Its state is unknown: skipped, failed its probe or unreadable, or its
    /// stored reset has passed.
    NotMeasured,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Verdict {
    pub decision: Decision,
    pub tag: Option<Tag>,
    /// Overflow profiles that reported a spend limit and have no active
    /// block yet: each is blocked, with one ALERT, by the cycle.
    pub new_blocks: Vec<ProfileName>,
    /// The earliest plan reset, for the `overflow:` log lines; `None` when
    /// unknown or when the verdict does not use overflow.
    pub next_plan_reset: Option<i64>,
    /// Plan logins of unknown state: unmeasured, probe failed, refused, or
    /// with a stored reset that has passed (issue #3558).
    pub unknown_plan: Vec<ProfileName>,
    /// Plan logins whose stored reset has passed and could affect the
    /// fallback decision. The cycle reads each again once.
    pub passed: Vec<ProfileName>,
    /// [`Self::unknown_plan`] when they alone kept work off the API key, for
    /// the ALERT; otherwise empty.
    pub key_held: Vec<ProfileName>,
    /// The plan logins that keep a usable marked overflow profile unused
    /// this cycle, each with its reason; empty when none does.
    pub overflow_held: Vec<(ProfileName, Hold)>,
    /// An eligible, unblocked credit candidate exists, even if the reset
    /// wait or another overflow rule defers moving to it.
    pub credit_available: bool,
    /// Issue #3689: the model whose week alone would have moved the live
    /// plan login onto overflow, which the rule declined; `None` otherwise.
    pub model_declined: Option<String>,
    /// Issue #3689: the plan login a due move takes ahead of overflow although
    /// its week for the named model is at or above `--week-at`; its session
    /// and all-models week pass `plan_capacity`. `None` otherwise.
    pub model_way: Option<(ProfileName, String)>,
}
