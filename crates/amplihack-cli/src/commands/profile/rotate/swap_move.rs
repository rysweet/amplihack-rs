//! The movement step of the journalled swap, split from `swap.rs`: the
//! atomic exchange and the move of the outgoing login to its folder, or,
//! issue #3988, the credit link's move in or move through (`credit_link`).
//! Returns the install time of the login now in `~/.claude` (issue #2218).

use super::{abandon, describe, drop_locks, ino_at, show, step};
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::{
    LoginExchange, abort_point, exchange_logins, move_login,
};
use crate::commands::profile::rotate::ledger::{Phase, RotateJournal, RotateState};
use crate::commands::profile::rotate::swap_check::credit_link_move::{
    self as credit_link, Route, Stopped,
};
use crate::commands::profile::store::ProfileStore;
use std::path::Path;

fn refused(msg: impl Into<String>) -> ProfileError {
    ProfileError::RotateRefused(msg.into())
}

/// Moves the logins: `l` is `~/.claude/.credentials.json`, `t` the incoming
/// profile's login and `s` the outgoing profile's path.
#[allow(clippy::too_many_arguments)]
pub(super) fn move_logins(
    store: &ProfileStore,
    rs: &RotateState,
    home: &Path,
    j: &mut RotateJournal,
    route: &Route,
    exchange: &dyn LoginExchange,
    (l, t, s): (&Path, &Path, &Path),
) -> Result<Option<i64>, ProfileError> {
    abort_point("rotate-J0");
    let linked = match route {
        Route::Exchange => None,
        Route::Fill => Some(credit_link::move_fill(rs, j, (l, t))),
        Route::In => Some(credit_link::move_in(rs, j, &j.to.clone(), (l, t, s))),
        Route::Through(rec) => Some(credit_link::move_through(
            rs,
            j,
            (&j.to.clone(), rec),
            (l, t, s),
        )),
    };
    match linked {
        Some(Ok(())) => {
            let at = crate::commands::profile::rotate::swap_finish::installed_at(home);
            step(rs, j, Phase::S2)?;
            return Ok(at);
        }
        Some(Err(Stopped::Nothing(e))) => return Err(abandon(store, rs, home, j, e)),
        Some(Err(Stopped::Moved(e))) => {
            // The journal stays for recovery, which settles by inodes.
            drop_locks(store, rs, home, j)?;
            return Err(e);
        }
        None => {}
    }
    if let Err(e) = exchange_logins(exchange, t, l) {
        // Only a target that still holds its own login was not exchanged.
        // A failed sync after the exchange still exchanged the logins: go
        // on as journalled, or they would be filed under the wrong profiles
        // with no journal to say so.
        match ino_at(t) {
            Some(ino) if ino == j.target_ino => {
                return Err(abandon(store, rs, home, j, refused(describe(e))));
            }
            // Cannot tell: the journal stays at J0 for recovery to settle.
            None => {
                return Err(ProfileError::RotateInconsistent(format!(
                    "the target login could not be checked after the exchange failed: {}",
                    describe(e)
                )));
            }
            Some(_) => {}
        }
        eprintln!("warning: {}; the swap goes on", describe(e));
    }
    // Issue #2218: the install time, read before anything else can write
    // the login. The refresh locks are still held, and they are held until
    // `finish` has recorded it.
    let live_login_at = crate::commands::profile::rotate::swap_finish::installed_at(home);
    step(rs, j, Phase::S1)?;
    if let Err(e) = move_login(t, s, &show) {
        // `~/.claude` already holds the incoming login, as after a finished
        // swap, so Claude may refresh it again. The journal stays at S1 and
        // the next recovery retries the move.
        drop_locks(store, rs, home, j)?;
        return Err(ProfileError::RotateInconsistent(format!(
            "the outgoing login could not be moved from {} to {}: {}",
            j.to,
            j.from,
            describe(e)
        )));
    }
    step(rs, j, Phase::S2)?;
    Ok(live_login_at)
}
