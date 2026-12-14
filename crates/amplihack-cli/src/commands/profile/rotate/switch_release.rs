//! `profile switch --none` (`release`): a child of `switch.rs` in its own
//! file, so both stay within the line budget. Issue #3774 adds the re-read
//! marker; issue #3733 clears the credit-pointer marker here too.

use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::{State, now};
use crate::commands::profile::pointer;
use crate::commands::profile::rotate::Released;
use crate::commands::profile::rotate::cycle::prototype_guard;
use crate::commands::profile::rotate::ledger::RotateState;
use crate::commands::profile::rotate::pin;
use crate::commands::profile::store::ProfileStore;

/// `profile switch --none`: under the rotate lock that `switch_live` holds
/// while it writes the pin and the default pointer, checks for and removes
/// both, so a concurrent switch either finishes first (and is undone) or
/// starts after (and stands), and neither is left behind. Issue
/// #3691: a busy lock is waited for with a blocking lock and no timer, never
/// refused. An error before the pin is removed leaves both files and the
/// ledger and says the rotation hold is still in place; an error removing
/// `.default` after the pin is gone says so. Either way the command exits
/// non-zero.
pub fn release(store: &ProfileStore) -> Result<Released, ProfileError> {
    let rs = RotateState::new(store.root());
    let held = |e: ProfileError| ProfileError::RotateReleaseFailed(e.to_string());
    prototype_guard(store.root()).map_err(held)?;
    let state = State::new(store.root()).map_err(held)?;
    let _lock = state.lock().map_err(held)?;
    // The pin first: when it cannot be removed, `.default` stays too.
    let pin = pin::clear(&rs).map_err(held)?;
    let default = pointer::exists(store.root());
    let cleared = pointer::clear(store.root());
    // #3774 and #3733: the re-read marker, and the credit-pointer marker
    // cleared with the pointer, so `profile switch --none` leaves no marker
    // that would take a pointer written later for the rotator's. Advisory,
    // so never a bar to release.
    rs.note_release(now(), cleared.is_ok());
    cleared.map_err(|e| ProfileError::RotateReleasePartial(e.to_string()))?;
    Ok(Released { pin, default })
}
