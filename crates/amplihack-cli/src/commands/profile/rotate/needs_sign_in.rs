//! Persistent sign-in state follows the preserved login, never the profile.
//! A replacement still has to pass ordinary incoming identity authorization.
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::{CREDS, movable_login};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::store::ProfileStore;
use serde::{Deserialize, Serialize};
use std::os::unix::fs::MetadataExt;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Login {
    pub dev: u64,
    pub ino: u64,
    pub size: u64,
    pub modified: (i64, i64),
}

impl Login {
    pub fn at(dir: &Path) -> Option<Self> {
        let path = dir.join(CREDS);
        if !movable_login(&path) {
            return None;
        }
        let m = std::fs::symlink_metadata(path).ok()?;
        Some(Self {
            dev: m.dev(),
            ino: m.ino(),
            size: m.len(),
            modified: (m.mtime(), m.mtime_nsec()),
        })
    }

    /// Renames keep these fields. A replacement or in-place sign-in write
    /// supersedes them. Ctime is deliberately excluded because rename sets it.
    pub fn matches(&self, dir: &Path) -> bool {
        Self::at(dir).as_ref() == Some(self)
    }

    pub fn valid(&self) -> bool {
        self.ino != 0 && (0..1_000_000_000).contains(&self.modified.1)
    }
}

pub fn blocked(ledger: &super::ledger::RotateLedger, name: &str, dir: &Path) -> bool {
    ledger
        .needs_sign_in
        .get(name)
        .is_some_and(|file| file.matches(dir))
}

/// Display classification for a token-less login that would otherwise look
/// like an API-key file. This evidence does not authorize recovery.
pub fn recorded_ended(
    ledger: Option<&super::ledger::RotateLedger>,
    name: &str,
    dir: &Path,
) -> bool {
    ledger.is_some_and(|l| {
        blocked(l, name, dir)
            || l.ended_observation
                .as_ref()
                .is_some_and(|file| file.matches(dir))
            || (l.live.as_deref() == Some(name)
                && l.live_kind.is_none()
                && (l.login_identity.is_some() || l.account.is_some())
                && l.live_credentials.as_ref().is_some_and(|proof| {
                    proof.profile == name && super::login_identity::retained_file(dir, proof)
                })
                && crate::commands::profile::usage_direct::token_present(dir)
                    == Err(crate::commands::profile::usage_direct::reason::NO_TOKEN))
    })
}

/// Display evidence only. This does not prove ownership or authorize a swap.
/// A preserved login's marker expires when replacement material supersedes it.
pub fn ended(ledger: Option<&super::ledger::RotateLedger>, name: &str, dir: &Path) -> bool {
    ledger.is_some_and(|l| {
        blocked(l, name, dir)
            || l.ended_observation
                .as_ref()
                .is_some_and(|file| file.matches(dir))
    }) || crate::commands::profile::usage_direct::token_present(dir)
        == Err(crate::commands::profile::usage_direct::reason::NO_TOKEN)
}

/// Capture parked files before identity reads. Only private, movable files
/// can later inherit a conclusive refusal. No credential contents are read.
pub(super) fn parked_files(
    store: &ProfileStore,
) -> Result<Vec<(ProfileName, Login)>, ProfileError> {
    Ok(store
        .list()?
        .into_iter()
        .filter_map(|raw| {
            let name = ProfileName::parse(&raw).ok()?;
            let dir = store.verify_profile_dir(&name).ok()?;
            Some((name, Login::at(&dir)?))
        })
        .collect())
}

/// Persist conclusive parked-login evidence under the state lock. The
/// marker follows this file and grants no live ownership or swap provenance.
pub(super) fn record_parked_ended(
    rs: &super::ledger::RotateState,
    store: &ProfileStore,
    before: Vec<(ProfileName, Login)>,
    refusals: &[(ProfileName, &'static str)],
) -> Result<(), ProfileError> {
    use crate::commands::profile::usage_direct::reason;
    let Some(mut ledger) = rs.load_ledger()? else {
        return Ok(());
    };
    let mut changed = false;
    for (name, file) in before {
        if !refusals
            .iter()
            .any(|(n, cause)| n == &name && *cause == reason::SIGN_IN_ENDED)
            || !store
                .verify_profile_dir(&name)
                .is_ok_and(|dir| file.matches(&dir))
        {
            continue;
        }
        if ledger.needs_sign_in.get(name.as_str()) != Some(&file) {
            ledger.needs_sign_in.insert(name.to_string(), file);
            changed = true;
        }
    }
    if changed {
        rs.save_ledger(&ledger)?;
    }
    Ok(())
}

/// Record a conclusive identity refusal for display while the state lock is
/// held. The caller captures `before` before reading identity. No read is added,
/// and neither the failed identity nor this marker supplies recovery authority.
pub(super) fn record_ended(
    rs: &super::ledger::RotateState,
    dir: &Path,
    before: Option<Login>,
    cause: Option<&str>,
) -> Result<(), ProfileError> {
    if cause != Some(crate::commands::profile::usage_direct::reason::SIGN_IN_ENDED) {
        return Ok(());
    }
    let Some(file) = before.filter(|file| file.matches(dir)) else {
        return Ok(());
    };
    let Some(mut ledger) = rs.load_ledger()? else {
        return Ok(());
    };
    if ledger.ended_observation.as_ref() != Some(&file) {
        ledger.ended_observation = Some(file);
        rs.save_ledger(&ledger)?;
    }
    Ok(())
}
