//! Record a hand-moved login whose unique recorded owner has no parked
//! copy. This changes the ledger only and never creates swap provenance.

use super::{Confirmed, Read, ino_ctime};
use crate::commands::profile::auto_switch::kit::{CREDS, State};
use crate::commands::profile::expected;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::guide::Fix;
use crate::commands::profile::rotate::identify::Account;
use crate::commands::profile::rotate::ledger::{RotateLedger, RotateState};
use crate::commands::profile::rotate::{needs_sign_in, precheck};
use crate::commands::profile::store::ProfileStore;
use crate::commands::profile::usage_direct::{reason, token_present};
use std::path::Path;

/// A unique usable ownership record and a safe, genuinely empty slot.
/// Unknown records cannot exclude conflicting ownership, so this path
/// refuses them. Unreadable login files with records naming other accounts
/// need no credential reads and do not block this ledger-only correction.
pub(in crate::commands::profile::rotate) fn candidate(
    store: &ProfileStore,
    account: &Account,
) -> Option<ProfileName> {
    let state = State::new(store.root()).ok()?;
    let mut matching = None;
    for raw in store.list().ok()? {
        let name = ProfileName::parse(&raw).ok()?;
        let record = expected::lookup(&state, &name).ok()??;
        if record.names(account) {
            if matching.is_some() {
                return None;
            }
            matching = Some(name);
        }
    }
    let name = matching?;
    let dir = store.verify_profile_dir(&name).ok()?;
    match std::fs::symlink_metadata(dir.join(CREDS)) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(name),
        // Issue #3988: the rotator's recorded link is no login of its own.
        Ok(_) if crate::commands::profile::rotate::swap_check::credit_linked(&dir.join(CREDS)) => {
            Some(name)
        }
        _ => None,
    }
}

/// Re-read identity and ownership, then revalidate absence and the live
/// inode/ctime before the atomic ledger write. No refresh or file movement
/// is performed, so interruption leaves either the old or the new ledger.
pub(in crate::commands::profile::rotate) fn confirm(
    store: &ProfileStore,
    rs: &RotateState,
    home: &Path,
    read: Read<'_>,
    c: &Confirmed<'_>,
) -> Result<Account, (String, Fix)> {
    let changed = || {
        (
            "login or ownership changed during recovery".to_string(),
            Fix::Retry,
        )
    };
    let dir = home.join(".claude");
    let here = read(&dir).map_err(|_| changed())?;
    if let Some(why) = precheck::record_check(store, rs, home)
        .or_else(|| precheck::record_only_check(store, home, &c.m, &c.env))
    {
        return Err(why);
    }
    if candidate(store, &here).as_ref() != Some(&c.m)
        || c.seen[0].is_none()
        || ino_ctime(&dir.join(CREDS)) != c.seen[0]
        || c.seen[1].is_some()
        || needs_sign_in::Login::at(&dir).is_none()
    {
        return Err(changed());
    }
    Ok(here)
}

/// The old ledger owner keeps its tokenless file. Bind the sign-in marker
/// to that file only when its existing ownership record agrees with the
/// retained ledger identity. This marker never authorizes moving a login.
pub(in crate::commands::profile::rotate) fn mark_previous(
    store: &ProfileStore,
    ledger: &mut RotateLedger,
    old: &ProfileName,
) {
    if ledger.live_kind.is_some() {
        return;
    }
    let Some(account) = ledger.login_identity.as_ref().and_then(|a| a.account()) else {
        return;
    };
    if !super::super::cred_identity::record_of(store, old).is_some_and(|r| r.names(&account)) {
        return;
    }
    let Ok(dir) = store.verify_profile_dir(old) else {
        return;
    };
    let before = needs_sign_in::Login::at(&dir);
    if token_present(&dir) == Err(reason::NO_TOKEN)
        && let Some(file) = before.filter(|f| f.matches(&dir))
    {
        ledger.needs_sign_in.insert(old.to_string(), file);
    }
}
