//! `profile switch --none` (`release`): a child of `switch.rs` in its own
//! file, so both stay within the line budget. Issue #3774 adds the marker.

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
    // Issue #3733: the rotator's record goes with the pointer, so a pointer
    // written later is never taken for the rotator's. A pointer that could
    // not be removed keeps its record, so it is never left looking like a
    // person's pointer that the rotator would not clear.
    let cleared = pointer::clear(store.root()).and_then(|()| pointer::rotator::clear(store.root()));
    rs.note_switch_reread(now()); // #3774: advisory, so never a bar to release.
    cleared.map_err(|e| ProfileError::RotateReleasePartial(e.to_string()))?;
    Ok(Released { pin, default })
}
