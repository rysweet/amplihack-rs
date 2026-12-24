//! Issue #3867: the credit fallback, `--credit-fallback PROFILE` or
//! `AMPLIHACK_ROTATE_CREDIT_FALLBACK`.
//!
//! The flag, then its variable (an empty variable counts as unset), then
//! none. The value must be a valid profile name; otherwise the error names
//! the flag or variable and shows the value escaped and cut. A rotator that
//! starts with a name that is not a profile in the store stops with an error
//! ([`CreditFallback::check`]), as a one-shot cycle and an autostart
//! launch do; that error, too, names the flag or variable the name came from.
//!
//! Naming a profile marks nothing as overflow: it stays a plan candidate, the
//! last one the cycle takes and the first it leaves (issue #4034,
//! `fallback_last.rs`). What the cycle does with it when no plan login has
//! room is in `credit_fallback_hook.rs`.

use super::shown;
use crate::commands::profile::ProfileError;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::store::ProfileStore;
use std::ffi::OsString;

/// `--credit-fallback` and its variable.
pub(super) const FLAG: (&str, &str) = ("--credit-fallback", "AMPLIHACK_ROTATE_CREDIT_FALLBACK");

/// The profile named as the credit fallback, if any, and where the name
/// came from (the flag or the variable), for the start check's error. The
/// name is leaked once when the settings are resolved, so `Settings` stays
/// `Copy`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CreditFallback(Option<&'static str>, &'static str);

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
        Ok(Self(Some(Box::leak(raw.into_boxed_str())), name))
    }

    /// An error unless the named profile, if any, is a profile in `store`.
    /// Checked when a rotator or a one-shot cycle starts, so a name that
    /// matches nothing is never taken for a working setting.
    pub fn check(self, store: &ProfileStore) -> Result<(), ProfileError> {
        let Self(Some(name), source) = self else {
            return Ok(());
        };
        if store.list()?.iter().any(|n| n == name) {
            return Ok(());
        }
        Err(ProfileError::RotateConfig(format!(
            "invalid rotate setting {source} {}: no such profile",
            shown(name)
        )))
    }

    /// The named profile, if any.
    pub fn name(self) -> Option<&'static str> {
        self.0
    }

    /// Whether `name` is the named profile.
    pub fn is(self, name: &ProfileName) -> bool {
        self.0 == Some(name.as_str())
    }

    /// Issue #3988: the fallback a hand switch takes from the running
    /// rotator's record, or from the variable when none runs, so the switch
    /// takes the link route the rotator would.
    pub fn named(name: &ProfileName) -> Self {
        Self(Some(Box::leak(name.to_string().into_boxed_str())), FLAG.0)
    }

    /// A setting naming `name`, for tests.
    #[cfg(test)]
    pub fn of(name: &'static str) -> Self {
        Self(Some(name), FLAG.0)
    }
}
