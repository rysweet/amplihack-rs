//! Issue #3813: `profile usage` reads an excluded login's usage with the
//! access token stored for it and nothing else. It makes no token refresh,
//! no identity request and no spend probe, and starts no `claude`. The row
//! stays `excluded`.
//!
//! Only `usage_cmd::run` calls [`RowReader::stored_only`], and only when the
//! exclude list could be read. The rotator, the capacity writers and
//! candidate selection never read an excluded login: `RowReader::profile`
//! still gives it `Probe::excluded`, and an excluded row is never recorded.
//!
//! | Stored token | Sent | Row |
//! |---|---|---|
//! | usable | one `GET /api/oauth/usage` | the figures, source `direct` |
//! | expired or absent | nothing | `excluded (<cause>; not refreshed)` |
//! | refused or unreadable file | nothing | `excluded (direct read: <reason>)` |
//! | request failed | the one `GET` | `excluded (direct read: <reason>)` |

use super::name::ProfileName;
use super::usage_cmd::{EXCLUDED_CELL, ErrorReason, Probe, Row, RowReader};
use super::usage_source::Spend;

impl Probe {
    /// An excluded login whose stored token is expired or absent (`cause`).
    /// Nothing was requested, and it is not an error row.
    pub(super) fn not_refreshed(cause: &'static str) -> Self {
        let mut p = Self::failed(ErrorReason::NotRefreshed(cause), None);
        p.spend = Spend::NotApplicable;
        p
    }
}

impl RowReader {
    /// One excluded profile, read with the token stored in `~/.claude` when
    /// `live`, else in its own directory, checked as every parked directory
    /// is. The probe mode, the overflow mark and the passive reading play no
    /// part, and no display-cache entry is written.
    #[cfg(unix)]
    pub(super) fn stored_only(&self, name: &ProfileName, live: bool) -> Probe {
        use super::usage_direct::{self, Stored, reason};
        let root = self.store.root();
        let dir = if live {
            // With no home the live login cannot be found; the read then
            // finds no file in a directory that does not exist.
            self.home.as_ref().map_or_else(
                || root.join(name.as_str()).join(".no-home"),
                |h| h.join(".claude"),
            )
        } else {
            match self.store.verify_profile_dir(name) {
                Ok(dir) => dir,
                Err(_) => {
                    let mut p = Probe::failed(ErrorReason::ProfileRefused, None);
                    p.spend = Spend::NotApplicable;
                    return p;
                }
            }
        };
        let location = super::usage_retry::Location {
            parent: self.home.as_deref().unwrap_or(root),
            slot: &root.join(name.as_str()),
        };
        let ep = &self.env.endpoints;
        let read =
            usage_direct::read_stored(ep, &dir, self.env.timeout, ep.usage_now_ms(), location);
        let p = match read {
            Ok(d) => Probe::direct(d),
            // Off Linux, or where the directory is not a real one, a
            // Keychain may hold the login, and reading it needs a child.
            Err(Stored::NotRefreshed(reason::NO_FILE)) if !real_dir(&dir) => Probe::excluded(),
            Err(Stored::NotRefreshed(cause)) => Probe::not_refreshed(cause),
            Err(Stored::Failed(f)) => {
                let mut p = Probe::direct_error(f.why);
                p.retry_until_ms = f.retry_until_ms;
                p.retry_held = f.held;
                p.spend = Spend::NotApplicable;
                p
            }
        };
        self.finish(p)
    }

    /// No direct read off Unix: the row is not read, as before #3813.
    #[cfg(not(unix))]
    pub(super) fn stored_only(&self, _name: &ProfileName, _live: bool) -> Probe {
        Probe::excluded()
    }
}

/// Whether `dir` is a directory itself, not a symlink, on Linux, where no
/// Keychain can hold the login in place of `.credentials.json`.
#[cfg(unix)]
fn real_dir(dir: &std::path::Path) -> bool {
    cfg!(target_os = "linux") && std::fs::symlink_metadata(dir).is_ok_and(|m| m.is_dir())
}

/// The text an excluded row shows in place of its figures: the table's
/// `SESSION` cell and the bar view's span. `None` for a row that is not
/// excluded, or whose usage was read and is shown as any other row's.
pub(super) fn cell(r: &Row) -> Option<String> {
    if !r.is_excluded() {
        return None;
    }
    match r.error? {
        ErrorReason::Excluded => Some(EXCLUDED_CELL.to_string()),
        e => Some(format!("excluded ({e})")),
    }
}

/// The `not_refreshed` value of the JSON outputs: the cause on a row whose
/// stored token was expired or absent, `None` on every other row.
pub(super) fn not_refreshed(r: &Row) -> Option<&'static str> {
    match r.error {
        Some(ErrorReason::NotRefreshed(cause)) => Some(cause),
        _ => None,
    }
}
