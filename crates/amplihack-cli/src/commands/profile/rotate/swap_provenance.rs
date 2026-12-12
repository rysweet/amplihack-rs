//! Issue #3808: durable file provenance from a completed credential exchange.
//!
//! A later failed login cannot supply its own ownership proof. Retain only
//! the incoming inode recorded before the exchange, with its device and
//! owning profile. Old journals and post-exchange replacements supply none.
use super::ledger::RotateJournal;
use super::login_identity::Bound;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LiveCredentials {
    pub profile: String,
    pub dev: u64,
    pub ino: u64,
}

/// Called only by swap completion after revalidating the incoming binding.
/// Recovery can authenticate a replacement file without making it the file
/// installed by the exchange. Such a replacement gets no recovery proof.
pub(super) fn completed(j: &RotateJournal, incoming: &Bound) -> Option<LiveCredentials> {
    let account = incoming.account()?;
    let identity = j.identity.as_ref()?.incoming.as_ref()?;
    let (dev, ino) = incoming.device_inode();
    if !identity.names(account) || j.target_dev != Some(dev) || j.target_ino != ino {
        return None;
    }
    Some(LiveCredentials {
        profile: j.to.clone(),
        dev,
        ino,
    })
}

#[cfg(test)]
#[path = "tests_issue_3808_provenance.rs"]
mod tests_issue_3808_provenance;
