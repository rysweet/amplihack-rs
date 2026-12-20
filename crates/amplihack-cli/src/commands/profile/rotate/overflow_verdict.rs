//! The overflow policy's input and output types, split from [`super`] for
//! its line budget: the [`OverflowInput`], the cycle's overflow [`Tag`], why
//! a plan login keeps a marked overflow profile unused ([`Hold`]), and the
//! [`Verdict`].

use super::super::decide::{Decision, Measured, Probed};
use super::super::settings::Settings;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::overflow::OverflowEntry;
use std::collections::BTreeSet;

pub struct OverflowInput<'a> {
    pub settings: &'a Settings,
    /// The profile live in `~/.claude`; `None` when no profile owns it.
    pub live_name: Option<&'a ProfileName>,
    pub live: &'a Probed,
    pub candidates: &'a [Measured],
    /// Plan logins left unmeasured this cycle because they are busy: they
    /// may have room, so they hold back the API key.
    pub unmeasured_plan: &'a [ProfileName],
    /// Profiles skipped as `directory refused` (issue #1698). Their logins
    /// cannot be checked, so a plan profile among them holds a move onto
    /// overflow, as an unknown probe does, until its directory is fixed.
    /// Overflow profiles among them are ignored.
    pub refused: &'a [ProfileName],
    /// The overflow entries, in any order: they are tried by tier, then in
    /// the order given within a tier.
    pub overflow: &'a [OverflowEntry],
    /// Issue #3997: the logins with no room this cycle whatever their
    /// reading: a limit event this cycle, a call not accepted this cycle, or
    /// (issue #3885) no way back. The API-key profile among them covers the
    /// entry at `PLATFORM_TIER`.
    pub no_room: &'a BTreeSet<ProfileName>,
    /// Issue #3728: the live login's session use projected one interval
    /// ahead (#2211), set only for a live credit login; `credit::trigger`.
    pub live_projected: Option<f64>,
    /// Issue #3860: the plan login the cycle's confirming read kept as the
    /// one that regains first (`fresh_regain::kept`). The move to the plan
    /// login that regains first takes it while it is among that move's
    /// targets with a known regain time ([`super::capacity::first_to_regain`]).
    pub regains_first: Option<&'a ProfileName>,
    /// Issue #3885: a named model's spent week counts on the live plan login
    /// (a standing step limit record or `--models`), so `live` is its
    /// reading as measured (`live_model_week::judge`).
    pub live_counted: bool,
    pub swapped_at: Option<i64>,
    pub now: i64,
}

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
    /// Issue #3860: it is weekly room above `--target-week-max`
    /// (`near::above_room`), which this cycle may not take.
    AboveCeiling,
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
    /// Issue #3997: the API-key profile, when this cycle's reading of it
    /// shows a spend limit. It has no room this cycle, and the cycle logs one
    /// line for it; nothing is stored.
    pub key_spent: Vec<ProfileName>,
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
    /// An eligible credit candidate with room exists, even if the reset
    /// wait or another overflow rule defers moving to it.
    pub credit_available: bool,
    /// Issue #3689: the model whose week alone would have moved the live
    /// plan login onto overflow, which the rule declined; `None` otherwise.
    pub model_declined: Option<String>,
    /// Issue #3689: the plan login a due move takes ahead of overflow although
    /// its week for the named model is at or above `--week-at`; its session
    /// and all-models week pass `plan_capacity`. `None` otherwise.
    pub model_way: Option<(ProfileName, String)>,
    /// Issue #3728: the live login is a credit login with no room this
    /// cycle, so it cannot
    /// still run. Issue #3736: a threshold never sets it ([`Self::move_due`]).
    pub live_spent: bool,
    /// Issue #3736: the live login is a credit login at a threshold or
    /// projected to reach `--session-at` (`credit::trigger`): a move is due,
    /// to a credit login below the line only. It can still run.
    pub move_due: bool,
    /// Issue #3736: the plan logins the plan-room guard left out of the
    /// targets (`overflow_near::guard`): at or above `--session-at` with
    /// more session use than a live plan login that can still run.
    pub session_line: Vec<ProfileName>,
    /// Issue #3758: set when the move off a live login that cannot serve
    /// took a plan login without session room by the margin; `None`
    /// otherwise, a move onto a login with session room included.
    pub serve_way: Option<ServeWay>,
    /// Issue #3860: the plan login above `--target-week-max` a move took as
    /// weekly room (`overflow_near::above_room`): off a live plan login that
    /// is spent or due to move (`affinity::above_ceiling`) or off overflow (`overflow_near::way_off`),
    /// for its swap line; `None` otherwise.
    pub above_ceiling: Option<ProfileName>,
    /// Issue #3860: weekly room above the ceiling (`overflow_near::Rooms`)
    /// alone held a per-token move off a live plan login that the wait gate
    /// would make this cycle, with every plan login known. Only then does a
    /// live login that is not spent move onto a login above the ceiling
    /// (`affinity::above_ceiling`).
    pub above_held: bool,
    /// Issue #3860, review round 7: the live plan login is itself weekly room
    /// above the ceiling and kept the work against a move onto a login past
    /// `--session-at` or a model week at `--week-at` (`overflow_near::keep_live`).
    /// The cycle's no-move reason then names that cause.
    pub live_kept: bool,
    /// Issue #3885: the #3689 rule (`overflow_near::model_only`) turned a
    /// move or the ALERT off a live plan login whose named week counts
    /// (`OverflowInput::live_counted`) into a stay. That login has no room
    /// for the counted model, so the move onto weekly room above the
    /// ceiling (`affinity::above_ceiling::last_resort`) may still take a
    /// plan login with room for it; credits stay out.
    pub model_held: bool,
}

impl Verdict {
    /// This verdict with [`Self::serve_way`] set to `way` (issue #3758).
    pub(super) fn serving(self, serve_way: Option<ServeWay>) -> Self {
        Self { serve_way, ..self }
    }

    /// This verdict with [`Self::above_held`] set (issue #3860).
    pub(super) fn held_above(self, above_held: bool) -> Self {
        Self { above_held, ..self }
    }

    /// This verdict with [`Self::live_kept`] set (issue #3860).
    pub(super) fn kept_live(self, live_kept: bool) -> Self {
        Self { live_kept, ..self }
    }

    /// This verdict with [`Self::above_ceiling`] set (issue #3860).
    pub(super) fn above(self, above_ceiling: Option<ProfileName>) -> Self {
        Self {
            above_ceiling,
            ..self
        }
    }
}

/// Issue #3758: a live overflow login that cannot serve.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unserving {
    /// A credit login that cannot spend: it has no room this cycle.
    CreditCannotSpend,
    /// The API key with no room this cycle.
    KeySpent,
}

/// Issue #3758: which way a move off a login that cannot serve took when no
/// plan login had session room by the margin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fallback {
    /// The best eligible plan login, below 100% of both windows.
    BelowFull,
    /// No plan login was eligible: the one that regains capacity first.
    RegainsFirst,
}

/// Issue #3758: why a move off a login that cannot serve took the plan
/// login `to` without session room by the margin, for the swap line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServeWay {
    pub to: ProfileName,
    pub live: Unserving,
    pub fallback: Fallback,
}
