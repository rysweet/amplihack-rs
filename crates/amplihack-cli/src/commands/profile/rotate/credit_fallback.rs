//! Issue #3867: the credit fallback, `--credit-fallback PROFILE` or
//! `AMPLIHACK_ROTATE_CREDIT_FALLBACK`.
//!
//! The flag, then its variable (an empty variable counts as unset), then
//! none. The value must be a valid profile name; otherwise the error names
//! the flag or variable and shows the value escaped and cut. A valid name
//! that matches no profile is accepted and never matches a candidate.
//!
//! The named profile stays an ordinary plan candidate: it is ranked as any
//! other, and naming it marks nothing as overflow. Only when the decision is
//! an ALERT (no plan login qualifies and no overflow move was chosen) does
//! [`apply`] move the host onto it, even with its usage reading full. A
//! standing block or a spend-limit report keeps it out, as do the rules
//! that keep any candidate out this cycle. It needs no rule to leave: once a
//! plan login has room, the ordinary relief move takes the host there.

use super::super::decide::{Decision, Measured, Reading, Reason};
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

/// Why the named fallback was not taken on an ALERT.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// A standing recorded block.
    Block,
    /// Its probe reported the spend limit this cycle.
    SpendLimit,
    /// Its probe failed: its room is unknown.
    Unread,
    /// Another rule keeps it out this cycle (a declined call, a model it
    /// cannot serve, or the organisation rule).
    KeptOut,
}

impl Refused {
    fn as_str(self) -> &'static str {
        match self {
            Self::Block => "it has a standing block",
            Self::SpendLimit => "its probe reported the spend limit",
            Self::Unread => "its usage could not be read",
            Self::KeptOut => "it is kept out this cycle",
        }
    }
}

/// The order hook. `decision` is the cycle's verdict before damping, `live`
/// the live login and whether it is overflow-marked, `measured` this
/// cycle's candidates, `blocked` whether a login has a standing block and
/// `kept_out` whether another rule (a declined call, a model it cannot
/// serve, the organisation rule) keeps it out. On an ALERT with the
/// fallback measured and free, the decision becomes a move onto it. The
/// note names the fallback when it is taken, refused or live.
pub fn apply(
    decision: &mut Decision,
    s: &Settings,
    live: (Option<&ProfileName>, bool),
    measured: &[Measured],
    (blocked, kept_out): (impl Fn(&ProfileName) -> bool, impl Fn(&Measured) -> bool),
) -> Option<String> {
    let fallback = s.credit_fallback;
    let name = fallback.name()?;
    let (live, marked) = live;
    if live.is_some_and(|n| fallback.is(n)) {
        let on = !matches!(decision, Decision::Swap { .. });
        return on.then(|| format!("on credit fallback {name}: no plan login has room"));
    }
    if *decision != Decision::Alert || marked {
        return None;
    }
    let c = measured.iter().find(|c| fallback.is(&c.name))?;
    let refused = if blocked(&c.name) {
        Some(Refused::Block)
    } else if c.spend_limit {
        Some(Refused::SpendLimit)
    } else if c.reading == Reading::Failed {
        Some(Refused::Unread)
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
