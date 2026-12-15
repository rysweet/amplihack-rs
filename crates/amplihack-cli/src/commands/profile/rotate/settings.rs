//! Rotate settings: the flag, then its `AMPLIHACK_ROTATE_*` variable, then
//! the default (D4). Values are unsigned decimal integers in range; an error
//! names the flag or variable and shows the value escaped and cut.

use super::TuneFlags;
use crate::commands::profile::ProfileError;
use crate::commands::profile::overflow::Gate;
use std::ffi::OsString;

/// Issue #3818: the models this host's sessions use (`--models`).
#[path = "host_models.rs"]
pub(super) mod host_models;
pub use host_models::HostModels;
/// Issue #3867: the profile taken when no plan login has room.
#[path = "credit_fallback.rs"]
pub(super) mod credit_fallback;
#[path = "credit_fallback_hook.rs"]
pub(super) mod credit_fallback_hook;
pub use credit_fallback::CreditFallback;
#[path = "approve_moves.rs"]
pub(super) mod approve_moves;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    pub session_at: u8,
    pub week_at: u8,
    pub margin: u8,
    pub upgrade_margin: u8,
    /// Seconds; 0 disables the hold.
    pub hold: u64,
    /// Seconds between `watch` cycles.
    pub interval: u64,
    /// Seconds: the rotator and auto-switch move onto an overflow profile
    /// only when the earliest plan reset is further away than this.
    pub overflow_wait: u64,
    /// Whether a plan reset that no reading reports may count as further
    /// away than `overflow_wait`. Off by default: with no known reset time
    /// nothing moves onto an overflow profile, because that move costs
    /// money and the plan login may come back in minutes.
    pub overflow_unknown_reset: bool,
    /// Issue #2910: the highest weekly use, in percent, at which a login may
    /// still be a swap target. Inclusive: a login at exactly this figure is
    /// eligible. Independent of `week_at`, and not part of the overflow
    /// [`Gate`], so auto-switch is unchanged.
    pub target_week_max: u8,
    /// Issue #3689: the models whose spent week alone may not send the host
    /// to pay-per-token (`--overflow-ignores-model-week`). Empty by default:
    /// overflow counts every per-model week.
    pub overflow_ignores_model_week: ModelSet,
    /// Issue #3750: seconds before a login's sign-in end time from which it
    /// is no target and, live, is left; 0 turns this off.
    pub sign_in_end_margin: u64,
    /// Issue #3750: days before a sign-in end time at which its first ALERT
    /// is written; 0 turns only that ALERT off.
    pub sign_in_end_alert_days: u64,
    /// Issue #3818: the models this host's sessions use (`--models`). Empty
    /// by default, which leaves every rule as it was.
    pub models: HostModels,
    /// Issue #3867: the profile the host takes, even with its reading full,
    /// when no plan login has room (`--credit-fallback`). None by default.
    pub credit_fallback: CreditFallback,
    /// Issue #3884: whether a rotator move adds Claude Code's account-move approvals (on by default).
    pub approve_account_moves: bool,
}

/// One setting: its flag, its variable, its default and its range.
struct Spec {
    flag: &'static str,
    var: &'static str,
    default: u64,
    min: u64,
    max: Option<u64>,
}

const SESSION_AT: Spec = Spec {
    flag: "--session-at",
    var: "AMPLIHACK_ROTATE_SESSION_AT",
    default: 85,
    min: 1,
    max: Some(100),
};
const WEEK_AT: Spec = Spec {
    flag: "--week-at",
    var: "AMPLIHACK_ROTATE_WEEK_AT",
    default: 90,
    min: 1,
    max: Some(100),
};
const MARGIN: Spec = Spec {
    flag: "--margin",
    var: "AMPLIHACK_ROTATE_MARGIN",
    default: 5,
    min: 0,
    max: Some(100),
};
const UPGRADE_MARGIN: Spec = Spec {
    flag: "--upgrade-margin",
    var: "AMPLIHACK_ROTATE_UPGRADE_MARGIN",
    default: 30,
    min: 0,
    max: Some(100),
};
const HOLD: Spec = Spec {
    flag: "--hold",
    var: "AMPLIHACK_ROTATE_HOLD",
    default: 3600,
    min: 0,
    max: None,
};
const OVERFLOW_WAIT: Spec = Spec {
    flag: "--overflow-wait",
    var: "AMPLIHACK_ROTATE_OVERFLOW_WAIT",
    default: 1800,
    min: 0,
    max: Some(604_800),
};
const OVERFLOW_UNKNOWN_RESET: Spec = Spec {
    flag: "--overflow-unknown-reset",
    var: "AMPLIHACK_ROTATE_OVERFLOW_UNKNOWN_RESET",
    default: 0,
    min: 0,
    max: Some(1),
};
const TARGET_WEEK_MAX: Spec = Spec {
    flag: "--target-week-max",
    var: "AMPLIHACK_ROTATE_TARGET_WEEK_MAX",
    default: 95,
    min: 1,
    max: Some(100),
};
const SIGN_IN_END_ALERT_DAYS: Spec = Spec {
    flag: "--sign-in-end-alert-days",
    var: "AMPLIHACK_ROTATE_SIGN_IN_END_ALERT_DAYS",
    default: 3,
    min: 0,
    max: Some(365),
};
const INTERVAL: Spec = Spec {
    flag: "--interval",
    var: "AMPLIHACK_ROTATE_INTERVAL",
    default: 600,
    min: 1,
    max: Some(86_400),
};

/// Shown value: the first 32 characters, escaped.
pub(super) fn shown(raw: &str) -> String {
    let head: String = raw.chars().take(32).collect();
    format!("{head:?}")
}

impl Spec {
    fn expected(&self) -> String {
        match self.max {
            Some(max) => format!("expected a whole number from {} to {max}", self.min),
            None => format!("expected a whole number from {} up", self.min),
        }
    }

    fn parse(&self, name: &str, raw: &str) -> Result<u64, ProfileError> {
        let fail = || {
            ProfileError::RotateConfig(format!(
                "invalid rotate setting {name} {}: {}",
                shown(raw),
                self.expected()
            ))
        };
        if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit()) {
            return Err(fail());
        }
        let v: u64 = raw.parse().map_err(|_| fail())?;
        if v < self.min || self.max.is_some_and(|max| v > max) {
            return Err(fail());
        }
        Ok(v)
    }

    fn resolve(
        &self,
        flag: Option<&str>,
        env: &dyn Fn(&str) -> Option<OsString>,
    ) -> Result<u64, ProfileError> {
        if let Some(raw) = flag {
            return self.parse(self.flag, raw);
        }
        match env(self.var).filter(|v| !v.is_empty()) {
            Some(v) => self.parse(self.var, &v.to_string_lossy()),
            None => Ok(self.default),
        }
    }
}

/// [`resolve`] for a rotator or one-shot cycle on `store`: an error, too,
/// when `--credit-fallback` names no profile in it (issue #3867).
pub fn resolve_for(
    store: &crate::commands::profile::store::ProfileStore,
    tune: &TuneFlags,
    interval: Option<&str>,
    env: &dyn Fn(&str) -> Option<OsString>,
) -> Result<Settings, ProfileError> {
    let s = resolve(tune, interval, env)?;
    s.credit_fallback.check(store)?;
    Ok(s)
}

/// The settings for this run. `interval` is the `--interval` flag of `start`
/// and `watch`; the one-shot form has none and gets the default.
pub fn resolve(
    tune: &TuneFlags,
    interval: Option<&str>,
    env: &dyn Fn(&str) -> Option<OsString>,
) -> Result<Settings, ProfileError> {
    // Percentages and margins are at most 100, so they fit in a u8.
    let pct =
        |spec: &Spec, flag: &Option<String>| spec.resolve(flag.as_deref(), env).map(|v| v as u8);
    Ok(Settings {
        session_at: pct(&SESSION_AT, &tune.session_at)?,
        week_at: pct(&WEEK_AT, &tune.week_at)?,
        margin: pct(&MARGIN, &tune.margin)?,
        upgrade_margin: pct(&UPGRADE_MARGIN, &tune.upgrade_margin)?,
        hold: HOLD.resolve(tune.hold.as_deref(), env)?,
        interval: INTERVAL.resolve(interval, env)?,
        overflow_wait: OVERFLOW_WAIT.resolve(tune.overflow_wait.as_deref(), env)?,
        overflow_unknown_reset: OVERFLOW_UNKNOWN_RESET
            .resolve(tune.overflow_unknown_reset.as_deref(), env)?
            == 1,
        target_week_max: pct(&TARGET_WEEK_MAX, &tune.target_week_max)?,
        overflow_ignores_model_week: ModelSet::resolve(
            tune.overflow_ignores_model_week.as_deref(),
            env,
        )?,
        sign_in_end_margin: super::sign_in_end::margin(tune.sign_in_end_margin.as_deref(), env)?,
        sign_in_end_alert_days: SIGN_IN_END_ALERT_DAYS
            .resolve(tune.sign_in_end_alert_days.as_deref(), env)?,
        models: HostModels::resolve(tune.models.as_deref(), env)?,
        credit_fallback: CreditFallback::resolve(tune.credit_fallback.as_deref(), env)?,
        approve_account_moves: approve_moves::resolve(tune.approve_account_moves.as_deref(), env),
    })
}

/// Issue #3765: `--session-at` and `--margin` from their variables only
/// (`AMPLIHACK_ROTATE_SESSION_AT`, `AMPLIHACK_ROTATE_MARGIN`), for the
/// `capacity:` line of `rotate status` when no running rotator recorded its
/// own. An invalid variable gives its default and a warning line; it is
/// never fatal. Each value comes with its own warning, so a caller that
/// takes one value from elsewhere drops only that value's warning.
pub fn session_line_from_env(
    env: &dyn Fn(&str) -> Option<OsString>,
) -> ((u8, Option<String>), (u8, Option<String>)) {
    let pct = |spec: &Spec| match spec.resolve(None, env) {
        // At most 100 (`Spec::max`), so it fits in a u8.
        Ok(v) => (v as u8, None),
        Err(e) => (
            spec.default as u8,
            Some(format!("{e}; using {}", spec.default)),
        ),
    };
    (pct(&SESSION_AT), pct(&MARGIN))
}

/// The overflow [`Gate`] from its four variables only
/// (`AMPLIHACK_ROTATE_OVERFLOW_WAIT`, `..._OVERFLOW_UNKNOWN_RESET`,
/// `..._SESSION_AT`, `..._WEEK_AT`), for auto-switch when no rotator runs.
/// Another `AMPLIHACK_ROTATE_*` variable, valid or not, plays no part.
pub fn gate_from_env(env: &dyn Fn(&str) -> Option<OsString>) -> Result<Gate, ProfileError> {
    Ok(Gate {
        wait: OVERFLOW_WAIT.resolve(None, env)?,
        unknown_reset: OVERFLOW_UNKNOWN_RESET.resolve(None, env)? == 1,
        session_at: SESSION_AT.resolve(None, env)? as u8,
        week_at: WEEK_AT.resolve(None, env)? as u8,
    })
}

/// Whether `g` holds values the rotator could have resolved: thresholds
/// from 1 to 100 and a wait of at most a week. A recorded gate that fails
/// this is not used.
pub fn gate_in_range(g: &Gate) -> bool {
    let pct =
        |spec: &Spec, v: u8| u64::from(v) >= spec.min && spec.max.is_none_or(|m| u64::from(v) <= m);
    pct(&SESSION_AT, g.session_at)
        && pct(&WEEK_AT, g.week_at)
        && OVERFLOW_WAIT.max.is_none_or(|m| g.wait <= m)
}

impl Settings {
    /// Explicit flags for the background process, so it reads no variable.
    pub fn to_args(self, with_interval: bool) -> Vec<String> {
        let mut args = Vec::new();
        for (flag, v) in [
            (SESSION_AT.flag, u64::from(self.session_at)),
            (WEEK_AT.flag, u64::from(self.week_at)),
            (MARGIN.flag, u64::from(self.margin)),
            (UPGRADE_MARGIN.flag, u64::from(self.upgrade_margin)),
            (HOLD.flag, self.hold),
            (OVERFLOW_WAIT.flag, self.overflow_wait),
            (
                OVERFLOW_UNKNOWN_RESET.flag,
                u64::from(self.overflow_unknown_reset),
            ),
            (TARGET_WEEK_MAX.flag, u64::from(self.target_week_max)),
            (super::sign_in_end::MARGIN.0, self.sign_in_end_margin),
            (SIGN_IN_END_ALERT_DAYS.flag, self.sign_in_end_alert_days),
            (approve_moves::FLAG.0, u64::from(self.approve_account_moves)),
        ] {
            args.push(flag.to_string());
            args.push(v.to_string());
        }
        if !self.overflow_ignores_model_week.is_empty() {
            args.push(IGNORES.0.to_string());
            args.push(self.overflow_ignores_model_week.to_string());
        }
        if !self.models.is_empty() {
            args.push(host_models::MODELS.0.to_string());
            args.push(self.models.to_string());
        }
        if let Some(name) = self.credit_fallback.name() {
            args.push(credit_fallback::FLAG.0.to_string());
            args.push(name.to_string());
        }
        if with_interval {
            args.push(INTERVAL.flag.to_string());
            args.push(self.interval.to_string());
        }
        args
    }
}

/// `$HOME`, which holds the live `~/.claude`.
pub fn home_dir() -> Result<std::path::PathBuf, ProfileError> {
    std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .map(std::path::PathBuf::from)
        .ok_or_else(|| ProfileError::RotateRefused("HOME is not set".into()))
}

/// `--overflow-ignores-model-week` and its variable.
const IGNORES: (&str, &str) = (
    "--overflow-ignores-model-week",
    "AMPLIHACK_ROTATE_OVERFLOW_IGNORES_MODEL_WEEK",
);

/// Issue #3689: the model labels `--overflow-ignores-model-week` names,
/// comma-separated, each compared with a per-model week's label without
/// regard to ASCII case. The labels are leaked once when the settings are
/// resolved, so [`Settings`] stays `Copy`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ModelSet(&'static [&'static str]);

impl ModelSet {
    /// The flag, then its variable, then the empty set. An empty label, one
    /// over 64 characters or one with a control character is an error that
    /// names the flag or variable.
    fn resolve(
        flag: Option<&str>,
        env: &dyn Fn(&str) -> Option<OsString>,
    ) -> Result<Self, ProfileError> {
        let var = env(IGNORES.1).filter(|v| !v.is_empty());
        let (name, raw) = match (flag, &var) {
            (Some(raw), _) => (IGNORES.0, raw.to_string()),
            (None, Some(v)) => (IGNORES.1, v.to_string_lossy().into_owned()),
            (None, None) => return Ok(Self::default()),
        };
        let labels: Vec<&str> = raw.split(',').map(str::trim).collect();
        let bad =
            |l: &&str| l.is_empty() || l.chars().count() > 64 || l.chars().any(char::is_control);
        if labels.iter().any(bad) {
            return Err(ProfileError::RotateConfig(format!(
                "invalid rotate setting {name} {}: expected model names separated by commas",
                shown(&raw)
            )));
        }
        let leaked: Vec<&'static str> = labels
            .into_iter()
            .map(|l| &*Box::leak(l.to_owned().into_boxed_str()))
            .collect();
        Ok(Self(Box::leak(leaked.into_boxed_slice())))
    }

    /// Whether `label` is one of the named models.
    pub fn contains(self, label: &str) -> bool {
        self.0.iter().any(|l| l.eq_ignore_ascii_case(label))
    }

    /// Whether no model is named.
    pub fn is_empty(self) -> bool {
        self.0.is_empty()
    }

    /// A set naming `labels`, for tests.
    #[cfg(test)]
    pub fn of(labels: &'static [&'static str]) -> Self {
        Self(labels)
    }
}

impl std::fmt::Display for ModelSet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0.join(","))
    }
}
