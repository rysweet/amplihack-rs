//! Issue #3867: the credit fallback, `--credit-fallback PROFILE` or
//! `AMPLIHACK_ROTATE_CREDIT_FALLBACK`.
//!
//! The flag, then its variable (an empty variable counts as unset), then
//! none. The value must be a valid profile name; otherwise the error names
//! the flag or variable and shows the value escaped and cut. A valid name
//! that matches no profile is accepted and never matches a candidate.
//!
//! The named profile stays an ordinary plan candidate: it is ranked as any
//! other, and naming it marks nothing as overflow. [`apply`] moves the host
//! onto it, even with its usage reading full, only when the cycle ends in an
//! ALERT *and* no plan login has room ([`no_plan_room`]). An ALERT alone is
//! not enough: the decision also ALERTs when the live login still has room
//! but no candidate clears the relief floor, and when `--hold` stops a move
//! to a ranked plan login. Taking credits there would spend them while plan
//! room exists, and the next cycle, starting from the fallback's full
//! reading, would move straight back (issue #3867 review).
//!
//! Only a standing *spend-limit* block, or a spend-limit report from its
//! probe this cycle, keeps the fallback out, as the issue states; a session
//! or week block does not, since a full window is the usual way the fallback
//! fills and credits are what carry it on. Nor does a failed probe: the
//! fallback is taken whatever its reading. The rules that keep any login out
//! this cycle (a declined call, a model it cannot serve, the organisation
//! rule) still apply. It needs no rule to leave: once a plan login has room,
//! the ordinary relief move takes the host there. A fallback that is also
//! marked overflow is never taken by this hook: the overflow rules govern it.
//!
//! While the fallback is live, each cycle that does not move says so in one
//! line, and why, but only while [`no_plan_room`] holds: the fallback can
//! also be live because it ranked best with room, and then the line would be
//! false. The cycle joins that line to the model-declined and sign-in-end
//! notes rather than putting it in their place.

use super::super::decide::target::{Block, LiveRoom, Unfit, fit};
use super::super::decide::{Decision, Measured, Reason};
use super::super::ledger::SPEND_LIMIT;
use super::super::spend_blocks::kind_label;
use super::{Settings, shown};
use crate::commands::profile::ProfileError;
use crate::commands::profile::name::ProfileName;
use std::ffi::OsString;

/// `--credit-fallback` and its variable.
pub(super) const FLAG: (&str, &str) = ("--credit-fallback", "AMPLIHACK_ROTATE_CREDIT_FALLBACK");

/// The profile named as the credit fallback, if any. The name is leaked
/// once when the settings are resolved, so `Settings` stays `Copy`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CreditFallback(Option<&'static str>);

impl CreditFallback {
    /// The flag, then its variable, then none.
    pub(super) fn resolve(
        flag: Option<&str>,
        env: &dyn Fn(&str) -> Option<OsString>,
    ) -> Result<Self, ProfileError> {
        let var = env(FLAG.1).filter(|v| !v.is_empty());
        let (name, raw) = match (flag, &var) {
            (Some(raw), _) => (FLAG.0, raw.to_string()),
            (None, Some(v)) => (FLAG.1, v.to_string_lossy().into_owned()),
            (None, None) => return Ok(Self::default()),
        };
        if ProfileName::parse(&raw).is_err() {
            return Err(ProfileError::RotateConfig(format!(
                "invalid rotate setting {name} {}: expected a profile name",
                shown(&raw)
            )));
        }
        Ok(Self(Some(Box::leak(raw.into_boxed_str()))))
    }

    /// The named profile, if any.
    pub fn name(self) -> Option<&'static str> {
        self.0
    }

    /// Whether `name` is the named profile.
    pub fn is(self, name: &ProfileName) -> bool {
        self.0 == Some(name.as_str())
    }

    /// A setting naming `name`, for tests.
    #[cfg(test)]
    pub fn of(name: &'static str) -> Self {
        Self(Some(name))
    }
}

/// Why the named fallback was not taken on an ALERT with no plan room.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// A standing spend-limit block: credits cannot carry it on.
    SpendBlock,
    /// Its probe reported the spend limit this cycle: the same limit, seen
    /// before any block is recorded.
    SpendLimit,
    /// Another rule keeps it out this cycle (a declined call, a model it
    /// cannot serve, or the organisation rule).
    KeptOut,
}

impl Refused {
    fn as_str(self) -> &'static str {
        match self {
            Self::SpendBlock => "it has a standing spend-limit block",
            Self::SpendLimit => "its probe reported the spend limit",
            Self::KeptOut => "it is kept out this cycle",
        }
    }
}

/// The live login, for [`apply`]: its name, whether it is overflow-marked,
/// and its room now (no room when it has a standing block, E11).
pub type Live<'a> = (Option<&'a ProfileName>, bool, LiveRoom);

/// What [`apply`] asks of the cycle about a login, in order: whether it is
/// overflow-marked, its standing block if any (`target::standing_block`), and whether
/// another rule keeps it out this cycle.
pub type Rules<O, B, K> = (O, B, K);

/// Whether no plan login has room: the live login (unless it is the
/// fallback) has no room now, and every other plan login that is not the
/// fallback has a standing block, is kept out this cycle, or is shown by
/// [`fit`] to have no room (a spend limit or a full window). A reading that
/// cannot be used, on the live login or another, leaves its room unknown,
/// which is not "no room": credits are not spent on a guess, and the
/// failed-probe damping and the freshness gate decide those cases. A login
/// above `--target-week-max` that still has room counts as room (issue
/// #3860 orders such logins before the fallback), so `fit` is applied with
/// no ceiling.
pub fn no_plan_room<O, B, K>(
    fallback: CreditFallback,
    live: Live<'_>,
    measured: &[Measured],
    rules: &Rules<O, B, K>,
) -> bool
where
    O: Fn(&ProfileName) -> bool,
    B: Fn(&ProfileName) -> Option<Block>,
    K: Fn(&Measured) -> bool,
{
    let (live_name, _, live_room) = live;
    let (overflow, block, kept_out) = rules;
    let live_is_fallback = live_name.is_some_and(|n| fallback.is(n));
    if !live_is_fallback && live_room != LiveRoom::NoRoom {
        return false;
    }
    measured
        .iter()
        .filter(|c| !fallback.is(&c.name) && Some(&c.name) != live_name)
        .filter(|c| !overflow(&c.name))
        .all(|c| block(&c.name).is_some() || kept_out(c) || known_full(c))
}

/// Whether `c`'s own reading shows it has no room: [`fit`] fails for a
/// reason other than an unusable reading.
fn known_full(c: &Measured) -> bool {
    fit(c, 100).is_err_and(|why| why != Unfit::NoReading)
}

/// The cycle's note from `other` (the model-declined or sign-in-end note)
/// and `fb` (the note [`apply`] gave): both when both are given, so the
/// fallback's note never takes the place of a failure note.
pub fn joined(other: Option<String>, fb: Option<String>) -> Option<String> {
    match (other, fb) {
        (Some(o), Some(f)) => Some(format!("{o}; {f}")),
        (o, f) => o.or(f),
    }
}

/// The order hook. `decision` is the cycle's verdict before damping,
/// `live` the live login ([`Live`]), `measured` this cycle's candidates and
/// `rules` what the cycle knows of each ([`Rules`]). On an ALERT with no
/// plan room ([`no_plan_room`]) and the fallback measured and not refused,
/// the decision becomes a move onto it. The note names the fallback when it
/// is taken or refused, or when it is live and [`no_plan_room`] holds.
pub fn apply<O, B, K>(
    decision: &mut Decision,
    s: &Settings,
    live: Live<'_>,
    measured: &[Measured],
    rules: Rules<O, B, K>,
) -> Option<String>
where
    O: Fn(&ProfileName) -> bool,
    B: Fn(&ProfileName) -> Option<Block>,
    K: Fn(&Measured) -> bool,
{
    let fallback = s.credit_fallback;
    let name = fallback.name()?;
    let (live_name, marked, _) = live;
    if live_name.is_some_and(|n| fallback.is(n)) {
        // The fallback is also an ordinary plan login, so it can be live
        // because it ranked best with room. The note states why the host is
        // on it, so it is given only when that reason holds this cycle.
        let on = !matches!(decision, Decision::Swap { .. })
            && no_plan_room(fallback, live, measured, &rules);
        return on.then(|| format!("on credit fallback {name}: no plan login has room"));
    }
    if *decision != Decision::Alert || marked || !no_plan_room(fallback, live, measured, &rules) {
        return None;
    }
    let (overflow, block, kept_out) = &rules;
    // A fallback that is also marked overflow is left to the overflow rules,
    // so its mark and the overflow gate keep their meaning.
    let c = measured
        .iter()
        .find(|c| fallback.is(&c.name) && !overflow(&c.name))?;
    let refused = if block(&c.name).map(|b| b.1) == Some(kind_label(SPEND_LIMIT)) {
        Some(Refused::SpendBlock)
    } else if c.spend_limit {
        Some(Refused::SpendLimit)
    } else if kept_out(c) {
        Some(Refused::KeptOut)
    } else {
        None
    };
    if let Some(why) = refused {
        return Some(format!(
            "credit fallback {name} not taken: {}",
            why.as_str()
        ));
    }
    *decision = Decision::Swap {
        to: c.name.clone(),
        reason: Reason::CreditFallback,
    };
    Some(format!(
        "moving onto credit fallback {name}: no plan login has room"
    ))
}
