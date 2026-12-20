//! The checks a swap runs before anything is written (D9), split from
//! `swap.rs`: `$HOME` and `~/.claude` ownership, the incoming profile's
//! account block and, issue #1700, the refusal of a login without OAuth for
//! a subscription profile. Also the name an adopted login's profile gets.

use super::identify::{LoginKind, login_kind};
use super::swap::{DOT_CLAUDE_NOT_PRIVATE, HOME_NOT_OWNED};
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::{CREDS, euid, exists, writable_by_others};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::store::ProfileStore;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

#[path = "credit_link.rs"]
pub(super) mod credit_link;
/// Issue #3988: a login path that holds the rotator's recorded credit link.
pub(crate) use credit_link::linked as credit_linked;
#[path = "credit_link_back.rs"]
pub(super) mod credit_link_back;
#[path = "credit_link_guard.rs"]
pub(super) mod credit_link_guard;
#[path = "credit_link_move.rs"]
pub(super) mod credit_link_move;
#[path = "credit_link_recover.rs"]
pub(super) mod credit_link_recover;
#[path = "credit_link_renew.rs"]
pub(super) mod credit_link_renew;
#[path = "credit_link_watch.rs"]
pub(super) mod credit_link_watch;
#[path = "credit_link_words.rs"]
pub(super) mod credit_link_words;
#[cfg(test)]
#[path = "tests_issue_3988_back.rs"]
mod tests_issue_3988_back;
#[cfg(test)]
#[path = "tests_issue_3988_guard.rs"]
mod tests_issue_3988_guard;
#[cfg(test)]
#[path = "tests_issue_3988_live.rs"]
mod tests_issue_3988_live;
#[cfg(test)]
#[path = "tests_issue_3988_locks.rs"]
mod tests_issue_3988_locks;
#[cfg(test)]
#[path = "tests_issue_3988_movable.rs"]
mod tests_issue_3988_movable;
#[cfg(test)]
#[path = "tests_issue_3988_renew.rs"]
mod tests_issue_3988_renew;
#[cfg(test)]
#[path = "tests_issue_3988_swap.rs"]
mod tests_issue_3988_swap;
#[cfg(test)]
#[path = "tests_issue_3988_switch.rs"]
mod tests_issue_3988_switch;
#[cfg(test)]
#[path = "tests_issue_3988_watch.rs"]
mod tests_issue_3988_watch;
#[cfg(test)]
#[path = "tests_issue_3988_words.rs"]
mod tests_issue_3988_words;
#[cfg(test)]
#[path = "tests_issue_4007.rs"]
mod tests_issue_4007;

fn refused(msg: impl Into<String>) -> ProfileError {
    ProfileError::RotateRefused(msg.into())
}

/// `$HOME` and `~/.claude` may be changed by this user only.
pub(super) fn check_home(home: &Path) -> Result<PathBuf, ProfileError> {
    if !home.is_absolute() {
        return Err(refused("HOME is not an absolute path"));
    }
    let m = fs::symlink_metadata(home).map_err(|_| refused("HOME cannot be read"))?;
    if m.file_type().is_symlink() || !m.is_dir() || m.uid() != euid() {
        return Err(refused(HOME_NOT_OWNED));
    }
    let dot = home.join(".claude");
    let m = fs::symlink_metadata(&dot).map_err(|_| refused("~/.claude cannot be read"))?;
    if m.file_type().is_symlink() || !m.is_dir() || m.uid() != euid() || writable_by_others(&m) {
        return Err(refused(DOT_CLAUDE_NOT_PRIVATE));
    }
    Ok(dot)
}

/// Issue #1700: the end of the refusal for a login without OAuth that would
/// leave `~/.claude` on the API key for a subscription profile.
const NO_OAUTH: &str = "has no oauth login and is not an API-key profile";

/// The refusal for `to`'s login file, which is not an OAuth login while
/// `to` is not an API-key profile.
pub(super) fn no_oauth(to: &ProfileName) -> ProfileError {
    refused(format!("{to} {NO_OAUTH}"))
}

/// Whether `e` is that refusal: the cycle writes its ALERT once per
/// profile, keyed `no_oauth:<to>`.
pub fn is_no_oauth(e: &ProfileError) -> bool {
    matches!(e, ProfileError::RotateRefused(m) if m.ends_with(NO_OAUTH))
}

/// Whether the login at `t` may make `to` live in `~/.claude`: an OAuth
/// login, or any login of an API-key profile.
pub(super) fn may_go_live(t: &Path, platform: bool) -> bool {
    platform || login_kind(t) == LoginKind::OAuth
}

pub(super) fn ino_at(path: &Path) -> Option<u64> {
    fs::symlink_metadata(path).ok().map(|m| m.ino())
}

/// `<parent>/.credentials.json`, for messages: never more of the path.
pub(super) fn show(p: &Path) -> String {
    let parent = p.parent().and_then(Path::file_name).unwrap_or_default();
    format!("{}/{}", parent.to_string_lossy(), CREDS)
}

const ADOPT_NAME: &str = "default-original";

/// The first free `default-original`, `default-original-2`, ... name.
pub fn adoption_name(store: &ProfileStore) -> Result<ProfileName, ProfileError> {
    for n in 1..=1000 {
        let raw = if n == 1 {
            ADOPT_NAME.to_string()
        } else {
            format!("{ADOPT_NAME}-{n}")
        };
        if !exists(&store.root().join(&raw)) {
            return ProfileName::parse(&raw);
        }
    }
    Err(refused("no free default-original name"))
}
