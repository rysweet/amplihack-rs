//! The `key: value` fields of `rotate status` that are built from the
//! ledger: `overflow:`, `api key:`, `blocked logins:` and `last cycle:`.
//! Pure formatting, split from `control.rs`, which starts and stops the
//! rotator process, to keep each file within the rotate line budget.

use super::super::daemon::{DaemonState, current_state};
use super::super::ledger::{LastCycle, RotateLedger, RotateState, active_blocks};
use super::super::log::timestamp;
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::now;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::store::ProfileStore;
use crate::commands::profile::usage_cmd::sanitize_display;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::Path;

/// The `last cycle:` value: when the last cycle ended, its outcome and its
/// overflow tag, or `-` before the first cycle.
pub(super) fn last_cycle_line(ledger: Option<&RotateLedger>) -> String {
    match ledger.and_then(|l| l.last_cycle.as_ref()) {
        Some(LastCycle {
            at,
            outcome,
            overflow,
            ..
        }) => {
            let tag = overflow.as_ref().map_or_else(String::new, |t| {
                format!(" overflow={}", sanitize_display(t, false))
            });
            format!(
                "{} {}{tag}",
                timestamp(*at),
                sanitize_display(outcome, false)
            )
        }
        None => "-".into(),
    }
}

/// The `overflow:` value: the marked profiles `names` in list order, each
/// with its active spend block, or `-`. An unreadable ledger (`Err`) adds
/// `(blocks unknown)` rather than showing no blocks.
pub(crate) fn overflow_line(
    names: &[ProfileName],
    ledger: Result<Option<&RotateLedger>, &ProfileError>,
    now: i64,
) -> String {
    if names.is_empty() {
        return "-".into();
    }
    let (blocks, unknown) = match ledger {
        Ok(l) => (l.map(|l| active_blocks(l, now)).unwrap_or_default(), false),
        Err(_) => (BTreeMap::new(), true),
    };
    let line = names
        .iter()
        .map(|n| match blocks.get(n.as_str()) {
            Some(b) => format!("{n} (blocked until {})", timestamp(b.until)),
            None => n.to_string(),
        })
        .collect::<Vec<_>>()
        .join(", ");
    if unknown {
        format!("{line} (blocks unknown)")
    } else {
        line
    }
}

/// The `api key:` line (issue #1700): the API-key profile the tier uses,
/// `(marked)` or `(not marked)` (issue #1804), with the active API-key
/// block, or `-`.
pub(crate) fn api_key_line(
    store: &ProfileStore,
    home: Option<&Path>,
    ledger: Option<&RotateLedger>,
) -> String {
    use crate::commands::profile::overflow::{PLATFORM_TIER, tiers_detail};
    // Issue #1804: the marked one, else the first by name, labelled.
    let marked = tiers_detail(store, home)
        .0
        .into_iter()
        .find(|e| e.tier == PLATFORM_TIER)
        .map(|e| e.name);
    let platforms = crate::commands::profile::kind::Ctx::load(store, home).platform_profiles(store);
    let (first, label) = match (marked, platforms.into_iter().next()) {
        (Some(m), _) => (m, "marked"),
        (None, Some(p)) => (p, "not marked"),
        (None, None) => return "-".into(),
    };
    match ledger.and_then(|l| super::super::platform_block::active(l, now())) {
        Some(b) => format!(
            "{first} ({label}) (blocked until {}, {})",
            timestamp(b.until),
            sanitize_display(&b.reason, false)
        ),
        None => format!("{first} ({label})"),
    }
}

/// The `blocked logins:` value (issue #2890): every login with an active
/// spend block that `overflow_shown` does not already list, in name order,
/// each as `<name> (blocked until <time>)`, joined by `, `; `-` when there
/// are none.
///
/// A step records a block for the login it ran under, which is usually a
/// plan login and so appears in no overflow list. [`overflow_line`]
/// describes the marked overflow profiles and is left exactly as it was, so
/// this field is where such a block is shown.
///
/// An unreadable ledger prints `-` and no `(blocks unknown)` suffix: that
/// suffix belongs to `overflow:`, which reports the same failure from the
/// same read on the same output, and repeating it would say the read failed
/// twice.
pub(crate) fn blocked_logins_line(
    overflow_shown: &[ProfileName],
    ledger: Result<Option<&RotateLedger>, &ProfileError>,
    now: i64,
) -> String {
    let Ok(Some(l)) = ledger else {
        return "-".into();
    };
    let shown = |n: &str| overflow_shown.iter().any(|o| o.as_str() == n);
    // `active_blocks` is a `BTreeMap`, so this is already in name order.
    let line = active_blocks(l, now)
        .into_iter()
        .filter(|(n, _)| !shown(n))
        .filter_map(|(n, b)| {
            ProfileName::parse(&n)
                .ok()
                .map(|n| format!("{n} (blocked until {})", timestamp(b.until)))
        })
        .collect::<Vec<_>>()
        .join(", ");
    if line.is_empty() { "-".into() } else { line }
}

/// Issue #3768: one `model limit:` line for each record of a limit on one
/// model standing at `now` (`at <= now < until`), on plan and credit logins
/// alike, with its login, model and end in UTC. Records that have ended
/// are left out, and there are no lines when none stands.
pub(crate) fn model_limit_lines(ledger: Option<&RotateLedger>, now: i64) -> Vec<String> {
    let Some(l) = ledger else {
        return Vec::new();
    };
    l.model_limits
        .all()
        .filter(|(_, _, rec)| rec.at <= now && now < rec.until)
        .map(|(login, model, rec)| {
            let login = sanitize_display(login, false);
            let kind = if rec.credit { " (credit)" } else { "" };
            let (m, until) = (model.noun(), timestamp(rec.until));
            format!("model limit: {login}{kind} {m} until {until}")
        })
        .collect()
}

/// Issue #3867: the credit fallback, for `rotate status` and `profile
/// usage`. While a rotator runs, its record (`rotator.json`) is final: the
/// fallback it records, or none when it records none or its record predates
/// the field. When no record for that process can be read, the fallback is
/// unknown. The reader's own `AMPLIHACK_ROTATE_CREDIT_FALLBACK` is not the
/// daemon's setting, so it is read only when no rotator runs, as the setting
/// a rotator started from that shell would take.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Fallback {
    /// A valid profile name.
    Named(ProfileName),
    /// None is set, or what is set is not a valid profile name.
    None,
    /// A rotator runs and its record cannot be read.
    Unknown,
}

/// The named fallback, for `profile usage`: `None` when none is set or it
/// is unknown.
pub(crate) fn credit_fallback(root: &Path) -> Option<ProfileName> {
    let state = current_state(&RotateState::new(root));
    match credit_fallback_with(root, state, &|k| std::env::var_os(k)) {
        Fallback::Named(n) => Some(n),
        Fallback::None | Fallback::Unknown => None,
    }
}

/// [`Fallback`] with the rotator's state and the environment given.
pub(crate) fn credit_fallback_with(
    root: &Path,
    state: DaemonState,
    env: &dyn Fn(&str) -> Option<OsString>,
) -> Fallback {
    let name = match state {
        DaemonState::Running(pid) => {
            let record = super::super::self_record::load(&RotateState::new(root));
            match record.ok().flatten().filter(|r| r.pid == pid) {
                Some(r) => r.credit_fallback,
                None => return Fallback::Unknown,
            }
        }
        _ => env(FALLBACK_VAR).map(|v| v.to_string_lossy().into_owned()),
    };
    match name.map(|n| ProfileName::parse(&n)) {
        Some(Ok(n)) => Fallback::Named(n),
        _ => Fallback::None,
    }
}

/// Issue #3157: the `shared live dir:` value: the running rotator's folder
/// from its start-up record, `off` when it records none, `unknown` when its
/// record cannot be read, and `-` when no rotator runs.
pub(crate) fn shared_live_line(root: &Path, state: DaemonState) -> String {
    let DaemonState::Running(pid) = state else {
        return "-".into();
    };
    let record = super::super::self_record::load(&RotateState::new(root));
    match record.ok().flatten().filter(|r| r.pid == pid) {
        Some(r) => (r.shared_live_dir.as_deref())
            .map_or_else(|| "off".into(), |d| sanitize_display(d, false)),
        None => "unknown".into(),
    }
}

/// The variable [`credit_fallback`] reads when no rotator runs.
const FALLBACK_VAR: &str = "AMPLIHACK_ROTATE_CREDIT_FALLBACK";

/// Issue #3867: the `credit fallback:` value: the name, with ` (live)` when
/// it is the live profile; `-` when none is set; `unknown` when a running
/// rotator's record cannot be read.
pub(crate) fn credit_fallback_line(fallback: &Fallback, live: Option<&str>) -> String {
    match fallback {
        Fallback::Named(n) if live == Some(n.as_str()) => format!("{n} (live)"),
        Fallback::Named(n) => n.to_string(),
        Fallback::None => "-".into(),
        Fallback::Unknown => "unknown".into(),
    }
}

#[cfg(test)]
#[path = "tests_issue_3157_status.rs"]
mod tests_issue_3157_status;
