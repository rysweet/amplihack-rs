//! Issue #3537: the logins a step's limit message writes no block on, and
//! the logins that are not plan logins.
//!
//! A credit login is an entry of the `overflow=` order that is not an
//! API-key profile, by the rotator's own tier reader
//! (`overflow::tiers_detail`). A full window is a credit login's normal state
//! while it serves overflow, so a step's limit message on a credit login that
//! the rotate ledger does not record as live writes no block: that login's
//! own probe, and the accepted-call check (`spend_blocks::call_check`),
//! decide whether it can serve. Issue #3568: a limit message on the live
//! credit login does write a block ([`is_live`]), because then the login the
//! rotator keeps live declines calls, and the cycle leaves it. Issue #3627: a
//! spend-limit message writes a block on any credit login, live or not, because
//! the probe cannot see a spend limit. An API-key
//! profile keeps its block, even when `overflow=` marks it, because its
//! probe reads 0%/0% and says nothing about its key.
//!
//! When the settings or the profile kinds cannot be read, no login is a
//! credit login here, and the block is written as before.

use super::super::ledger::{RotateLedger, RotateState};
use crate::commands::profile::auto_switch::config::{self, FileState};
use crate::commands::profile::kind;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::overflow::{OverflowEntry, PLATFORM_TIER, tiers_detail};
use crate::commands::profile::store::ProfileStore;
use crate::commands::profile::usage_cmd::home_dir;
use crate::commands::recipe::run::limit_patterns::LimitKind;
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

/// Issue #3568: whether the rotate ledger `l` records `login` as the live
/// login. Issue #3733: or the rotator's credit pointer under `rs` names it:
/// new launches use it as they would a live credit login, so a session,
/// weekly or credits limit met there writes its block, and that block ends
/// the pointer at the next alerting cycle (`credit_pointer`).
pub(in crate::commands::profile::rotate) fn is_live(
    rs: &RotateState,
    l: &RotateLedger,
    login: &str,
) -> bool {
    use crate::commands::profile::rotate::credit_pointer::rotator_pointed;
    l.live.as_deref() == Some(login)
        || rotator_pointed(&rs.root).is_some_and(|p| p.as_str() == login)
}

/// Issue #3568: whether the rotate ledger under `rs`, read without the lock,
/// records `login` as live ([`is_live`]). A ledger that cannot be read
/// records no live login. The writer asks again under the lock before it
/// stores a block.
pub(in crate::commands::profile::rotate) fn live_in(rs: &RotateState, login: &ProfileName) -> bool {
    matches!(rs.load_ledger(), Ok(Some(l)) if is_live(rs, &l, login.as_str()))
}

/// Issue #3702: [`super::note_limit_block`] for a limit whose message may
/// state a window's reset ([`limit_patterns::spend_window`]). A spend limit
/// whose message states the session or weekly reset is, on a plan login,
/// that window being full: the block and its ALERT name the window, and the
/// block ends when a reading shows the window reset. A credit login keeps
/// the spend limit (issue #3627).
///
/// [`limit_patterns::spend_window`]: crate::commands::recipe::run::limit_patterns::spend_window
pub fn note_window_block(
    root: &Path,
    login: &ProfileName,
    at: i64,
    until: Option<i64>,
    kind: LimitKind,
    window: Option<LimitKind>,
) {
    let plan = || !is_credit_login(root, home_dir().as_deref(), login);
    let kind = match window {
        Some(w) if kind == LimitKind::Spend && plan() => w,
        _ => kind,
    };
    super::note_limit_block(root, login, at, until, kind);
}
