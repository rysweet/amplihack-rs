//! Issue #3769: `profile switch` onto a credit login (marked `overflow=`)
//! with a running session, on a host where no move can leave a link (issue
//! #3988), writes only the default pointer and the switch record. Moving that login would log its session out; launches through the
//! pointer use its folder directly. Only the running-session refusal is
//! lifted: auto-switch's hold on the login still refuses, and an earlier
//! rotation pin, which this switch neither writes nor clears, is printed.

use super::candidates::auto_switch_skip;
use super::identify::Skip;
use super::ledger::RotateState;
use super::log::msg;
use super::observe::Snap;
use super::pin;
use super::switch::skip_refusal;
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::State;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::overflow::PLATFORM_TIER;
use crate::commands::profile::store::ProfileStore;

/// `name` is a credit login (not at the API-key tier) that the locked
/// snapshot skips for a running session, on a host where no move can leave
/// a link (issue #3988). When `/proc` cannot be scanned
/// every profile counts as having one; the pointer-only switch moves and
/// pins nothing, so that is safe.
pub(super) fn credit_session(snap: &Snap, name: &ProfileName) -> bool {
    snap.overflow
        .iter()
        .any(|e| &e.name == name && e.tier != PLATFORM_TIER)
        && snap
            .skips
            .iter()
            .any(|(n, s)| n == name && *s == Skip::NoLink)
}

/// The refusal for such a login when auto-switch has also lent it away, put
/// another account's login in its folder, or parked it: the pointer would
/// then send launches to a folder without that profile's login. The
/// snapshot records one skip per profile, session first, so this reads the
/// auto-switch ledger and parked folder itself, as `candidates` does. A
/// ledger that cannot be read fails the switch.
pub(super) fn auto_switch_held(
    store: &ProfileStore,
    snap: &Snap,
    name: &ProfileName,
) -> Result<Option<String>, ProfileError> {
    let state = State::new(store.root())?;
    let ledger = state.load_ledger()?;
    Ok(auto_switch_skip(&state.root, &ledger, name)
        .and_then(|skip| skip_refusal(store, snap, name, skip)))
}

/// The stdout of a pointer-only switch: the one line, and a second naming
/// an earlier rotation pin that still holds the rotator.
pub(super) fn print_pointed(store: &ProfileStore, name: &ProfileName) {
    println!("{}", msg::switch_pointer_only_note(name));
    if let Some(line) = msg::switch_pointer_only_held(&pin::read(&RotateState::new(store.root()))) {
        println!("{line}");
    }
}

/// The stdout of a switch that moved or found the login live, and the
/// warning when the running rotator may not honour the hold.
pub(super) fn print_held(store: &ProfileStore, name: &ProfileName) {
    println!("Default for new launches: {name}");
    println!("Rotation held on {name} until `amplihack profile switch --none`.");
    super::warn_switch_hold(store.root());
}
