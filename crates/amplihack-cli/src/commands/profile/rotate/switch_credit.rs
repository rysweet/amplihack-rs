//! Issue #3769: `profile switch` onto a credit login (marked `overflow=`)
//! with a running session writes only the default pointer and the switch
//! record. Moving that login would log its session out; launches through the
//! pointer use its folder directly. Only the running-session refusal is
//! lifted: auto-switch's hold on the login still refuses, and an earlier
//! rotation pin, which this switch neither writes nor clears, is printed.
//!
//! Issue #3987: the login `--credit-fallback` names is a credit login here
//! too, though it is not marked overflow. The name is the running rotator's
//! (its start-up record), or the variable's when no rotator runs.

use super::TuneFlags;
use super::candidates::auto_switch_skip;
use super::control::credit_fallback;
use super::identify::Skip;
use super::ledger::RotateState;
use super::log::msg;
use super::observe::Snap;
use super::pin;
use super::settings::{self, Settings};
use super::switch::skip_refusal;
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::State;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::overflow::PLATFORM_TIER;
use crate::commands::profile::store::ProfileStore;
use std::path::Path;

/// `name` is a credit login (not at the API-key tier) that the locked
/// snapshot skips for a running session. When `/proc` cannot be scanned
/// every profile counts as having one; the pointer-only switch moves and
/// pins nothing, so that is safe.
pub(super) fn credit_session(snap: &Snap, name: &ProfileName) -> bool {
    snap.overflow
        .iter()
        .any(|e| &e.name == name && e.tier != PLATFORM_TIER)
        && snap
            .skips
            .iter()
            .any(|(n, s)| n == name && *s == Skip::SessionRunning)
}

/// [`credit_session`] for a hand switch: also the named credit fallback
/// (issue #3987) when the snapshot skips it for a running session.
pub(super) fn hand_credit_session(s: &Settings, snap: &Snap, name: &ProfileName) -> bool {
    credit_session(snap, name)
        || (s.credit_fallback.is(name)
            && (snap.skips.iter()).any(|(n, k)| n == name && *k == Skip::SessionRunning))
}

/// The settings a hand switch decides with: the defaults, and the credit
/// fallback by [`credit_fallback`]. A name that is no longer valid is none.
pub(super) fn hand_settings(root: &Path) -> Result<Settings, ProfileError> {
    let tune = TuneFlags {
        credit_fallback: credit_fallback(root).map(|n| n.to_string()),
        ..TuneFlags::default()
    };
    settings::resolve(&tune, None, &|_| None)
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
