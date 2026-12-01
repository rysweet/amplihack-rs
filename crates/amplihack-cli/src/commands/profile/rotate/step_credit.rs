//! Issue #3537: the logins a step's limit message writes no block on, and
//! the logins that are not plan logins.
//!
//! A credit login is an entry of the `overflow=` order that is not an
//! API-key profile, by the rotator's own tier reader
//! (`overflow::tiers_detail`). The rotator's probe of a credit login already
//! blocks it on a spend-limit reading, and a full window is its normal state
//! while it serves overflow, so a step's limit message there writes no
//! block: whether the login can serve is the probe's to decide. An API-key
//! profile keeps its block, even when `overflow=` marks it, because its
//! probe reads 0%/0% and says nothing about its key.
//!
//! When the settings or the profile kinds cannot be read, no login is a
//! credit login here, and the block is written as before.

use crate::commands::profile::auto_switch::config::{self, FileState};
use crate::commands::profile::kind;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::overflow::{OverflowEntry, PLATFORM_TIER, tiers_detail};
use crate::commands::profile::store::ProfileStore;
use std::path::Path;

/// The entries `overflow=` marks under `root`, or `None` when the settings
/// file cannot be read.
fn marked(root: &Path) -> Option<Vec<OverflowEntry>> {
    match config::read(root) {
        FileState::Valid(c) => Some(c.overflow_order()),
        FileState::Missing => Some(Vec::new()),
        FileState::Corrupt => None,
    }
}

/// The credit logins under `root`: the marked entries that are not API-key
/// profiles. Nothing is read beyond the settings when nothing is marked.
pub(in crate::commands::profile::rotate) fn credit_logins(
    root: &Path,
    home: Option<&Path>,
) -> Vec<ProfileName> {
    if marked(root).is_none_or(|m| m.is_empty()) {
        return Vec::new();
    }
    let store = ProfileStore::new(root.to_path_buf());
    tiers_detail(&store, home)
        .0
        .into_iter()
        .filter(|e| e.tier != PLATFORM_TIER)
        .map(|e| e.name)
        .collect()
}

/// Whether `login` is a credit login under `root`. The kinds are read only
/// when `overflow=` marks `login`.
pub(in crate::commands::profile::rotate) fn is_credit_login(
    root: &Path,
    home: Option<&Path>,
    login: &ProfileName,
) -> bool {
    marked(root).is_some_and(|m| m.iter().any(|e| &e.name == login))
        && credit_logins(root, home).contains(login)
}

/// Every login under `root` that is not a plan login: each entry
/// `overflow=` marks and every API-key profile. `None` when the settings or
/// the kinds cannot be read, so that no block is taken for a plan login's.
pub(in crate::commands::profile::rotate) fn not_plan(
    root: &Path,
    home: Option<&Path>,
) -> Option<Vec<ProfileName>> {
    let marked = marked(root)?;
    let store = ProfileStore::new(root.to_path_buf());
    let kinds = kind::Ctx::load(&store, home);
    if kinds.corrupt() {
        return None;
    }
    let mut out = kinds.try_platform_profiles(&store)?;
    out.extend(marked.into_iter().map(|e| e.name));
    Some(out)
}
