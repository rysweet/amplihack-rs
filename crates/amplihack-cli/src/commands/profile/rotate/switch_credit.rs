//! Issue #3769: `profile switch` onto a credit login (marked `overflow=`)
//! with a running session writes only the default pointer and the switch
//! record. Moving that login would log its session out; launches through the
//! pointer use its folder directly. Only the running-session refusal is
//! lifted: auto-switch's hold on the login still refuses, and an earlier
//! rotation pin, which this switch neither writes nor clears, is printed.

use super::alert::clear_alert;
use super::candidates::auto_switch_skip;
use super::identify::Skip;
use super::ledger::{LastCycle, RotateState, SWITCHED};
use super::log::msg;
use super::observe::Snap;
use super::pin;
use super::switch::skip_refusal;
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::{State, now};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::overflow::PLATFORM_TIER;
use crate::commands::profile::store::ProfileStore;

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

/// The `last_cycle.outcome` written by a pointer-only `profile switch`
/// (issue #3769): only the default pointer changed, so `~/.claude` keeps the
/// login it had, possibly the one that hit its limit. The record claims no
/// capacity and no room: `rotator_status` reads an outcome it does not know
/// as neither, so no usage-limit wait and no limit-resume hook wakes on it.
pub const POINTED: &str = "pointed";

/// Records the switch as the ledger's last cycle.
///
/// A switch that moved a login, or found it live already (`pinned`), records
/// outcome [`SWITCHED`], measured now, and clears the alert. The person chose
/// the login now in `~/.claude`, so the limit-resume hook treats it as
/// capacity measured at the switch: a session stopped on a limit before now
/// is woken, one stopped later is not. Held cycles leave this record in place
/// (`cycle.rs`).
///
/// A pointer-only switch (issue #3769) records [`POINTED`] with no
/// `measured_at` and leaves the alert. `~/.claude` keeps the login it had,
/// which is usually the one that ran out, so nothing about it was chosen or
/// measured, and a `switched` record would wake every run waiting on it into
/// the same limit (#2857).
pub(super) fn record_switch(rs: &RotateState, pinned: bool) -> Result<(), ProfileError> {
    let mut l = rs.load_ledger()?.unwrap_or_default();
    let t = now();
    let (outcome, measured_at) = if pinned {
        clear_alert(&mut l);
        (SWITCHED, Some(t))
    } else {
        (POINTED, None)
    };
    l.last_cycle = Some(LastCycle {
        at: t,
        measured_at,
        outcome: outcome.into(),
        overflow: None,
        live_room: if pinned { None } else { Some(false) },
    });
    rs.save_ledger(&l)
}

#[cfg(test)]
#[path = "tests_switch_pointed.rs"]
mod tests;
