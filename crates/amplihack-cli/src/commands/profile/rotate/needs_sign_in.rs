//! Persistent sign-in state follows the preserved login, never the profile.
//! A replacement still has to pass ordinary incoming identity authorization.
use crate::commands::profile::auto_switch::kit::{CREDS, movable_login};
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

/// Display evidence only. This does not prove ownership or authorize a swap.
/// A preserved login's marker expires when replacement material supersedes it.
pub fn ended(ledger: Option<&super::ledger::RotateLedger>, name: &str, dir: &Path) -> bool {
    ledger.is_some_and(|l| blocked(l, name, dir))
        || crate::commands::profile::usage_direct::token_present(dir)
            == Err(crate::commands::profile::usage_direct::reason::NO_TOKEN)
}
