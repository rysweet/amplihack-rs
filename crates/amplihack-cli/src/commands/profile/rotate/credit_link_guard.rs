//! Issue #3988: the credit link and a change to the host login made outside
//! the rotator. A link in a profile's folder names the host path, so it
//! follows whatever login is there. A host-side `/login` to another account,
//! or hand-change handling recording another profile live, would otherwise
//! leave a session on that folder signed in to the other login, with no line
//! in the log to say so.
//!
//! Each cycle, and each `profile switch`, checks the record first, after
//! swap recovery and before the put back, the renewal ahead and hand-change
//! handling:
//!
//! - the ledger's live profile must be the record's profile, and
//! - the host login must sign in to the account the ledger authorised for
//!   it (read without a refresh).
//!
//! When either fails and the link still stands, the rotator removes the link
//! and its record ([`removed_line`]): the folder then holds no login, as it
//! did after a swap before the link, and hand-change handling deals with the
//! host as before. The link is only a name; no login is removed. When the
//! link no longer stands (removed by hand, or replaced by a login in that
//! folder), the record is cleared ([`stale_line`]) so the folder counts as
//! having a login of its own again. A host read, or a ledger read, that
//! fails holds the put back and the renewal ahead off for this cycle
//! ([`Guard::Unverified`]); an unreadable ledger meets its own stop later in
//! the prelude.

use super::credit_link::{At, Record, clear, load};
use crate::commands::profile::ProfileError;
use crate::commands::profile::rotate::identify::Account;
use crate::commands::profile::rotate::ledger::RotateState;
use std::path::Path;

/// What the check found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::commands::profile::rotate) enum Guard {
    /// No record, or the host login is the record's profile's.
    Fine,
    /// The host login could not be read; link steps wait a cycle.
    Unverified(String),
    /// The link no longer stood and the host is not the record's profile's
    /// login: the record is cleared. The text is the log line.
    Cleared(String),
    /// The link stood over a host login that is not the record's
    /// profile's: the link and its record are removed (a read-only run
    /// only reports it). The text is the log line.
    Removed(String),
}

/// The log line for a link removed because the host moved on without the
/// rotator.
pub fn removed_line(profile: &str, why: &str) -> String {
    format!("credit link: removed the {profile} link, because {why}")
}

/// The log line for a record cleared after its link went.
pub fn stale_line(profile: &str) -> String {
    format!(
        "credit link: ended for {profile}: the link is gone and the host sign-in is no longer {profile}'s"
    )
}

/// The log line for a host login that could not be read.
pub fn unverified_line(profile: &str, cause: &str) -> String {
    format!(
        "credit link: the host sign-in could not be read ({cause}); put back and renewal ahead for {profile} wait"
    )
}

/// Why the host is not the record's profile's login (`Ok(Some)`), or that
/// it is (`Ok(None)`); `Err` when the evidence could not be read. `read`
/// reads the account of the login in a folder, without a refresh.
fn mismatch(
    rs: &RotateState,
    home: &Path,
    r: &Record,
    read: &dyn Fn(&Path) -> Result<Account, &'static str>,
) -> Result<Option<String>, String> {
    let ledger = rs
        .load_ledger()
        .map_err(|e| format!("the rotate ledger could not be read: {e}"))?;
    let live = ledger.as_ref().and_then(|l| l.live.clone());
    if live.as_deref() != Some(r.profile.as_str()) {
        let now = live.map_or_else(|| "no profile".to_string(), |p| format!("profile {p}"));
        return Ok(Some(format!("the rotate ledger records {now} live")));
    }
    let identity = ledger
        .and_then(|l| l.login_identity)
        .ok_or("no authorised account is recorded")?;
    let found = read(&home.join(".claude"))?;
    if identity.names(&found) {
        return Ok(None);
    }
    Ok(Some(format!(
        "the host signs in to an account other than {}'s",
        r.profile
    )))
}

/// Runs the check for the record in `rs`, if any. `write` is false in a
/// read-only run, which reports a stale record without clearing it.
pub(in crate::commands::profile::rotate) fn check(
    rs: &RotateState,
    home: &Path,
    read: &dyn Fn(&Path) -> Result<Account, &'static str>,
    write: bool,
) -> Result<Guard, ProfileError> {
    let Some(r) = load(rs)? else {
        return Ok(Guard::Fine);
    };
    let why = match mismatch(rs, home, &r, read) {
        Ok(None) => return Ok(Guard::Fine),
        Ok(Some(why)) => why,
        Err(cause) => return Ok(Guard::Unverified(unverified_line(&r.profile, &cause))),
    };
    if r.at() == At::Standing {
        if write {
            unlink(rs, &r)?;
        }
        return Ok(Guard::Removed(removed_line(&r.profile, &why)));
    }
    if write {
        clear(rs)?;
    }
    Ok(Guard::Cleared(stale_line(&r.profile)))
}

/// Removes the recorded link, checked again just before, then its record.
fn unlink(rs: &RotateState, r: &Record) -> Result<(), ProfileError> {
    if r.at() == At::Standing {
        std::fs::remove_file(r.path())?;
        super::credit_link::sync(r.path())?;
    }
    clear(rs)
}

/// The check as the prelude runs it. `Err(reason)` stops the cycle;
/// `Ok(false)` holds the put back and the renewal ahead off this cycle. A
/// read-only run clears nothing.
pub(in crate::commands::profile::rotate) fn in_cycle(
    ctx: &crate::commands::profile::rotate::cycle::Ctx,
    out: &mut crate::commands::profile::rotate::log::Sink,
) -> Result<bool, String> {
    let t = crate::commands::profile::auto_switch::kit::now();
    let read = |dir: &Path| ctx.identity_budget.read(&ctx.identity, dir);
    match check(&ctx.rs, &ctx.home, &read, !ctx.read_only) {
        Ok(Guard::Fine) => Ok(true),
        Ok(Guard::Cleared(line) | Guard::Removed(line)) => {
            out.emit(t, &line);
            Ok(true)
        }
        Ok(Guard::Unverified(line)) => {
            out.emit(t, &line);
            Ok(false)
        }
        Err(e) => Err(format!("the credit link record could not be read: {e}")),
    }
}
