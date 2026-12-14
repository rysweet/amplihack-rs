//! Why `profile switch` refuses a login the rotator would not swap to
//! (issue #1691): the candidate skip reason from the prelude's snapshot, as
//! a refusal the person can act on.

use crate::commands::profile::auto_switch::kit::{CREDS, exists, now};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::identify::Skip;
use crate::commands::profile::rotate::observe::Snap;
use crate::commands::profile::rotate::swap::{LOGIN_NOT_MOVABLE, NO_STORED_LOGIN_HINT};
use crate::commands::profile::store::ProfileStore;

/// Why the rotator would not swap to `name`, if it would not: the reason
/// `identify::candidates` recorded for it in the prelude's snapshot, taken
/// under the lock just before the swap. "Whatever the rotator refuses, the
/// switch refuses as well" (issue #1691): every skip reason refuses, the
/// `excluded` and `parked` ones included, so a switch never moves a login
/// that a running session, an auto-switch lease or a hosted login depends
/// on. When `/proc` cannot be scanned every profile counts as having a
/// running session, as it does for the rotator. The swap repeats the file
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
        Skip::SessionRunning if !snap.sees_sessions => {
            "running sessions cannot be seen here, so its login may be in use".to_string()
        }
        Skip::SessionRunning => {
            "a running process has CLAUDE_CONFIG_DIR set to it; end that session first".to_string()
        }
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
