//! Why `profile switch` refuses a login the rotator would not swap to
//! (issue #1691): the candidate skip reason from the prelude's snapshot, as
//! a refusal the person can act on.

use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::{CREDS, exists, now};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::identify::Skip;
use crate::commands::profile::rotate::ledger::RotateState;
use crate::commands::profile::rotate::log::msg;
use crate::commands::profile::rotate::observe::Snap;
use crate::commands::profile::rotate::swap::{LOGIN_NOT_MOVABLE, NO_STORED_LOGIN_HINT};
use crate::commands::profile::rotate::swap_check::credit_link_move::HOME_LOGIN_APPEARED;
use crate::commands::profile::store::ProfileStore;
use std::fs;
use std::path::Path;

/// Nothing at all is at the login path of `~/.claude`.
pub(super) fn nothing_at_login_path(home: &Path) -> bool {
    fs::symlink_metadata(home.join(".claude").join(CREDS))
        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
}

/// Issue #4137: the refusal when `switch` may not fill a `~/.claude` without
/// a login: something came to the login path while the switch ran
/// (`none_at_start`), something was there all along, or `~/.claude` had a
/// login once. `None` when nothing at all is there and the ledger never
/// named a live login. The prelude has settled any swap journal.
pub(in crate::commands::profile::rotate) fn not_new(
    rs: &RotateState,
    home: &Path,
    none_at_start: bool,
) -> Result<Option<String>, ProfileError> {
    let why = match fs::symlink_metadata(home.join(".claude").join(CREDS)) {
        Ok(_) if none_at_start => return Ok(Some(HOME_LOGIN_APPEARED.to_string())),
        Ok(_) => Some("something that is not a usable login is there"),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => rs
            .load_ledger()?
            .filter(|l| l.live.is_some() || l.previous.is_some() || l.swapped_at.is_some())
            .map(|_| "the rotate ledger names a login that was live"),
        Err(_) => Some("its login path cannot be read"),
    };
    Ok(why.map(|why| format!("{}: {why}", msg::NO_LOGIN)))
}

/// Why the rotator would not swap to `name`, if it would not: the reason
/// `identify::candidates` recorded for it in the prelude's snapshot, taken
/// under the lock just before the swap. "Whatever the rotator refuses, the
/// switch refuses as well" (issue #1691): every skip reason refuses, the
/// `excluded` and `parked` ones included, so a switch never moves a login
/// that an auto-switch lease or a hosted login depends
/// on. Issue #3988: a running session refuses only where no move can leave
/// a link in its folder. The swap repeats the file
/// checks behind `no login` and `no account`.
pub(in crate::commands::profile::rotate) fn not_a_candidate(
    store: &ProfileStore,
    snap: &Snap,
    name: &ProfileName,
) -> Option<String> {
    let skip = snap
        .skips
        .iter()
        .find_map(|(n, s)| (n == name).then_some(*s))?;
    skip_refusal(store, snap, name, skip)
}

/// The refusal [`not_a_candidate`] gives for `skip`; `None` for
/// [`Skip::Live`].
pub(in crate::commands::profile::rotate) fn skip_refusal(
    store: &ProfileStore,
    snap: &Snap,
    name: &ProfileName,
    skip: Skip,
) -> Option<String> {
    let why = skip.as_str();
    let detail = match skip {
        // Checked by the caller; a live target moves nothing.
        Skip::Live => return None,
        Skip::Refused => "its directory is a symlink, not owned by you, \
                          or open to group or other users"
            .to_string(),
        Skip::NoLogin if !exists(&store.root().join(name.as_str()).join(CREDS)) => {
            return Some(format!(
                "profile {name} {NO_STORED_LOGIN_HINT} {name}` first"
            ));
        }
        Skip::NoLogin => LOGIN_NOT_MOVABLE.to_string(),
        Skip::NotOAuth => "its login file holds no subscription login".to_string(),
        Skip::NoLink if !snap.sees_sessions => format!(
            "running sessions cannot be seen here, and a move cannot leave a link ({})",
            snap.link_unavailable.unwrap_or("unknown")
        ),
        Skip::NoLink => format!(
            "a running process has CLAUDE_CONFIG_DIR set to it, and a move cannot leave a link ({})",
            snap.link_unavailable.unwrap_or("unknown")
        ),
        Skip::Excluded => format!(
            "it is in the auto-switch exclude list; remove it with \
             `amplihack profile auto-switch exclude --remove {name}`, or from \
             the shared exclude file when it is listed there, first"
        ),
        Skip::Leased => "auto-switch has lent its login to another profile's session".to_string(),
        Skip::Hosting => "its directory holds another account's login for auto-switch".to_string(),
        Skip::Parked => "auto-switch has parked its own login".to_string(),
        Skip::NoAccount => snap
            .candidate_refusals
            .iter()
            .find(|(n, _)| n == name)
            .map_or_else(
                || "its trusted login identity is unavailable".to_string(),
                |(_, cause)| format!("its trusted login identity is unavailable: {cause}"),
            ),
        Skip::SignInEnd => snap.sign_in_ends.get(name.as_str()).map_or_else(
            || "its sign-in ends within --sign-in-end-margin".to_string(),
            |e| {
                let at = crate::commands::profile::sign_in_end::utc(Some(*e));
                if *e <= now() {
                    format!("its sign-in ended at {at}; the end has passed; sign in to it again")
                } else {
                    format!(
                        "its sign-in ends at {at}, within --sign-in-end-margin; sign in to it again"
                    )
                }
            },
        ),
        Skip::NeedsSignIn => snap
            .candidate_refusals
            .iter()
            .find(|(n, _)| n == name)
            .map_or_else(
                || "its login cannot be renewed; sign in to it again".to_string(),
                |(_, cause)| format!("its login cannot be renewed ({cause}); sign in to it again"),
            ),
    };
    Some(format!(
        "profile {name} is not a rotate candidate ({why}): {detail}"
    ))
}
