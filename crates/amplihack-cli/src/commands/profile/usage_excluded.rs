//! Issue #3813: `profile usage` reads an excluded login's usage with the
//! access token stored for it and nothing else. It makes no token refresh,
//! no identity request and no spend probe, and starts no `claude`. The row
//! is `excluded`, unless (issue #3849) its stored sign-in is expired or
//! absent.
//!
//! Only `usage_cmd::run` calls [`RowReader::stored_only`], and only when the
//! exclude list could be read. The rotator, the capacity writers and
//! candidate selection never read an excluded login: `RowReader::profile`
//! still gives it `Probe::excluded`, and an excluded row is never recorded.
//!
//! | Stored token | Sent | Row (`STATE`) |
//! |---|---|---|
//! | usable | one `GET /api/oauth/usage` | the figures, source `direct` (`excluded`) |
//! | expired | nothing | `sign-in expired (not refreshed)` (`sign-in expired`) |
//! | `claudeAiOauth` with no token | nothing | `not signed in (no oauth token)` (`sign-in ended`) |
//! | no `claudeAiOauth` object (an API-key profile) | nothing | `excluded (not probed)` (`excluded`) |
//! | no credentials file | nothing | `excluded (not probed)` (`excluded`) |
//! | refused or unreadable file | nothing | `excluded (direct read: <reason>)` (`excluded`) |
//! | request failed | the one `GET` | `excluded (direct read: <reason>)` (`excluded`) |
//!
//! Issue #3849: `excluded` names the hand-made list only. A stored sign-in
//! that is expired or has no token, in a login file with a `claudeAiOauth`
//! object, is named as the sign-in, with the words an unlisted login's would
//! get; [`state`] and [`sign_in_cell`] give them, and
//! `profile verify` uses the same. The row is still never recorded, counted
//! or floored, and still sorts last ([`Row::is_excluded`]). A login that is
//! not excluded, whose row has source `direct` because its direct read
//! stopped on an expired token it could not refresh, gets the same `STATE`
//! and cell. A row read through the `claude` fallback keeps the state that
//! read gave. On a row that is not excluded, `sign-in ended` takes
//! precedence, since an ended sign-in cannot be refreshed.

use super::name::ProfileName;
use super::usage_cmd::{EXCLUDED_CELL, ErrorReason, Probe, Row, RowReader};
use super::usage_source::{Source, Spend};

/// Issue #3849: the `STATE` of a login whose stored access token has expired
/// and was not refreshed, whether or not the login is on the exclude list.
pub(super) const SIGN_IN_EXPIRED: &str = "sign-in expired";

/// The `STATE` of a login whose sign-in has ended (issue #3808).
pub(super) const SIGN_IN_ENDED: &str = "sign-in ended";

/// Whether `cause` is the direct read's expired-token cause. Off Unix no
/// stored token is read, so there is no such cause.
fn expired(cause: &str) -> bool {
    #[cfg(unix)]
    return cause == super::usage_direct::reason::EXPIRED;
    #[cfg(not(unix))]
    {
        let _ = cause;
        false
    }
}

/// Whether `cause` shows a login that has ended, as an unlisted login's
/// direct read decides it (`no oauth token`).
fn ended(cause: &str) -> bool {
    #[cfg(unix)]
    return super::usage_direct::reason::ended_login(cause);
    #[cfg(not(unix))]
    {
        let _ = cause;
        false
    }
}

/// Issue #3849: whether `cause` names a stored sign-in that cannot be used
/// as it is: an expired token, or a file with a `claudeAiOauth` object but
/// no OAuth token. A missing file is not one: a Keychain may hold the login,
/// so that row keeps `excluded`.
fn unusable_cause(cause: &str) -> bool {
    expired(cause) || ended(cause)
}

/// Issue #3849: the `STATE` for a stored sign-in that cannot be used as it
/// is, by its `cause`, the state an unlisted login with the same file gets:
/// [`SIGN_IN_EXPIRED`] for an expired token, else [`SIGN_IN_ENDED`]. Only
/// the two causes [`unusable_cause`] accepts reach it: a listed row is
/// given a cause only through [`RowReader::stored_only`] and
/// [`stored_cause`], which apply that filter, and an unlisted row only with
/// an expired token ([`unusable_sign_in`]). A missing credentials file is
/// never one of them, even when the file appears between two reads.
pub(super) fn sign_in_state(cause: &str) -> &'static str {
    debug_assert!(unusable_cause(cause), "{cause}");
    if expired(cause) {
        SIGN_IN_EXPIRED
    } else {
        SIGN_IN_ENDED
    }
}

/// Issue #3849: the `SESSION` cell, the bar view's span and the `profile
/// verify` text for a stored sign-in that cannot be used as it is.
pub(super) fn sign_in_cell(cause: &'static str) -> String {
    if expired(cause) {
        format!("{SIGN_IN_EXPIRED} (not refreshed)")
    } else {
        ErrorReason::NotSignedIn(cause).to_string()
    }
}

/// Issue #3849: why a row's stored sign-in could not be used, when that is
/// what the row shows: an excluded login whose stored token was expired or
/// absent, or a login that is not excluded whose row has source `direct`
/// because its direct read stopped on an expired token that it could not
/// refresh, and whose sign-in has not ended. A row read through the
/// `claude` fallback keeps the state that read gave. `None` on every other
/// row: on a row that is not excluded, an ended sign-in takes precedence.
fn unusable_sign_in(r: &Row) -> Option<&'static str> {
    if r.sign_in_ended && !r.is_excluded() {
        return None;
    }
    match r.error? {
        ErrorReason::NotRefreshed(cause) => Some(cause),
        ErrorReason::Direct(why) if expired(why) && r.source == Some(Source::Direct) => Some(why),
        _ => None,
    }
}

/// Issue #3849: the `STATE` of a row whose stored sign-in was found expired
/// or absent, listed or not; `None` on every other row.
pub(super) fn state(r: &Row) -> Option<&'static str> {
    unusable_sign_in(r).map(sign_in_state)
}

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
        use super::usage_direct::{self, Stored};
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
            Err(Stored::NotRefreshed(cause)) if unusable_cause(cause) && oauth_login(&dir) => {
                Probe::not_refreshed(cause)
            }
            // An API-key profile, a missing file (a Keychain may hold the
            // login, and a file that appears after the read does not count)
            // or one that cannot count as evidence: the row keeps
            // `excluded`.
            Err(Stored::NotRefreshed(_)) => Probe::excluded(),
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

/// Issue #3849: why the login stored in `dir` cannot be used as it is, read
/// from the file only, as [`RowReader::stored_only`] decides it: `None` when
/// it can be, when the file cannot be used for another reason, when it is
/// missing, or when it holds no `claudeAiOauth` object.
#[cfg(unix)]
pub(super) fn stored_cause(dir: &std::path::Path, now_ms: i64) -> Option<&'static str> {
    super::usage_direct::stored_cause(dir, now_ms)
        .filter(|cause| unusable_cause(cause) && oauth_login(dir))
}

/// Whether the login file in `dir` holds a `claudeAiOauth` object, read
/// from the file only and never from a Keychain. Only such a listed login
/// is given a sign-in state: an API-key profile (`{}` or another object
/// with no `claudeAiOauth` key) has no sign-in to renew, and with no file
/// a Keychain may hold the login, so either keeps `excluded`.
#[cfg(unix)]
fn oauth_login(dir: &std::path::Path) -> bool {
    use super::auto_switch::kit::CREDS;
    use super::rotate::identify::{LoginKind, login_kind};
    login_kind(&dir.join(CREDS)) == LoginKind::OAuth
}

/// The text an excluded row shows in place of its figures: the table's
/// `SESSION` cell and the bar view's span. `None` for a row that is not
/// excluded, or whose usage was read and is shown as any other row's.
/// Issue #3849: a stored sign-in that is expired or absent is named as the
/// sign-in ([`sign_in_cell`]), not as the list, and an expired one is named
/// the same way on a row that is not excluded.
pub(super) fn cell(r: &Row) -> Option<String> {
    if let Some(cause) = unusable_sign_in(r) {
        return Some(sign_in_cell(cause));
    }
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
