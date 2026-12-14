//! Issue #3733: the live login is spent and the only usable credit login has
//! a session running from its own folder. A swap onto it stays refused, since
//! it would move that login file into `~/.claude` under the running session.
//! Instead the cycle points new launches at the credit login through the
//! default pointer, which moves no login file, and logs that in one line.
//!
//! The rotator acts only when no pointer exists, and names the login it
//! pointed at in the ledger (`credit_pointed`). It never changes a pointer a
//! person set: `profile switch` writes the pointer and clears the marker
//! (`switch::record_switch`), so a pointer a person wrote is never taken
//! for the rotator's, even when it names the same login. The arrangement ends at the rotator's next move: a swap, or a
//! stay on a live login with room. Then the pointer is cleared if it still
//! names that login, and the marker is cleared either way. It also ends in
//! any alerting cycle in which that login stops being the one usable in-use
//! credit login, for example when it gets a spend block.
//!
//! Nothing else ends it. A cycle held by an unreadable pin, a stay without
//! a fresh reading (`StayedUnread`) or a rotator that is not running leaves
//! the pointer in place; `profile rotate status` shows it. A launch on it
//! does not pin the credit login for its descendants (`launch::command`),
//! so nothing outlives the pointer.
//!
//! `profile switch --none` removes the pointer and the marker together
//! (`switch_release::release`). It does not stop the rotator: while the live
//! login is still spent and the credit login is still the one usable in-use
//! credit login, the next alerting cycle finds no pointer and writes it
//! again, since a host is never to be left on a spent login while a credit
//! login answers. To keep new launches off the credit login, point them at
//! another profile with `profile switch <name>` (a pointer a person set is
//! never changed) or stop the rotator.
//!
//! A usage-limit wait on `~/.claude` that began before the pointer was
//! written ends when it appears (`limit_wait::fingerprint::Watch::credit_pointer`),
//! and its retry resolves the launch again, so a step already waiting on
//! the spent login moves to the credit login too.

use super::alert::NO_CAPACITY;
use super::capacity::Room;
use super::cycle::{Ctx, CycleOutcome};
use super::decide::Reading;
use super::decide::target_msg::{KEY_CREDIT_SESSION, Line};
use super::decide::target_seen::Seen;
use super::ledger::{RotateLedger, RotateState, active_blocks};
use super::observe::{Snap, live_name};
use super::swap_back::full;
use super::switch::spend_blocked;
use super::switch_credit::{auto_switch_held, credit_session};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::{ProfileError, pointer};
use std::path::Path;

/// The ALERT key kind of the line that replaces the `session running` ALERT
/// while new launches use the credit login.
pub const KEY_CREDIT_POINTED: &str = "no-capacity/credit-pointed";

/// The pointer's name when it is the one this rotator wrote.
fn ours(root: &Path, l: &RotateLedger) -> Option<ProfileName> {
    let marked = l.credit_pointed.as_deref()?;
    pointer::read(root)
        .ok()
        .flatten()
        .filter(|p| p.as_str() == marked)
}

/// The credit logins a running session keeps from being a swap target that
/// have no active spend block and no auto-switch hold. Blocks are read from
/// the cycle's ledger `l` as well as the stored one, so a block this cycle
/// recorded (a credit login's spent reading or refused call) already counts.
fn usable_in_use(
    ctx: &Ctx,
    snap: &Snap,
    l: &RotateLedger,
) -> Result<Vec<ProfileName>, ProfileError> {
    let blocked = active_blocks(l, (ctx.now)());
    let mut usable = Vec::new();
    for e in &snap.overflow {
        if credit_session(snap, &e.name)
            && !blocked.contains_key(e.name.as_str())
            && spend_blocked(&ctx.rs, snap, &e.name)?.is_none()
            && auto_switch_held(&ctx.store, snap, &e.name)?.is_none()
            && !usable.contains(&e.name)
        {
            usable.push(e.name.clone());
        }
    }
    Ok(usable)
}

/// The one credit login new launches should use this cycle: `line` is the
/// `session running` ALERT, no credit login is otherwise available, the live
/// login is full or blocked and has no room by [`Room`]'s rule, and exactly
/// one credit login is usable but in use. `None` when any of that fails.
///
/// A live login past `--session-at` or `--week-at` but read fresh below 100%
/// has room ([`Room::Fresh`]): its ALERT is advisory and the cycle is a stay,
/// which [`end`] treats as the next move. Pointing there would write the
/// pointer and clear it in the same cycle, so no pointer is written for it.
fn wanted(
    ctx: &Ctx,
    snap: &Snap,
    (live, seen, room): (&Reading, &Seen, Room),
    l: &RotateLedger,
    line: &Line,
) -> Result<Option<ProfileName>, ProfileError> {
    let spent = full(live, &ctx.settings) || seen.live_blocked.is_some();
    let spent = spent && room != Room::Fresh;
    if line.key_kind != KEY_CREDIT_SESSION || seen.credit_available || !spent {
        return Ok(None);
    }
    Ok(match &usable_in_use(ctx, snap, l)?[..] {
        [to] => Some(to.clone()),
        _ => None,
    })
}

/// The ALERT-branch line of a real cycle. When [`wanted`] names a login and
/// the pointer is absent (or already this rotator's, naming that login), the
/// pointer names that login and the line says so. Otherwise `line` as given.
///
/// A pointer this rotator wrote whose login is no longer the wanted one (it
/// got a spend block or an auto-switch hold, its session ended, or the live
/// login stopped being spent) is cleared with its marker in the same cycle,
/// so new launches never stay routed to a credit login that no longer
/// answers while the cycle keeps alerting.
pub(super) fn point(
    ctx: &Ctx,
    snap: &Snap,
    seen: (&Reading, &Seen, Room),
    l: &mut RotateLedger,
    line: Line,
) -> Result<Line, ProfileError> {
    let root = ctx.store.root();
    let wanted = wanted(ctx, snap, seen, l, &line)?;
    let mut held = ours(root, l);
    if held.is_some() && held != wanted {
        pointer::clear(root)?;
        l.credit_pointed = None;
        held = None;
    }
    let Some(to) = wanted else {
        return Ok(line);
    };
    if held.is_none() {
        if pointer::exists(root) {
            return Ok(line);
        }
        // The marker first: a pointer is never left that no ledger owns.
        l.credit_pointed = Some(to.to_string());
        ctx.rs.save_ledger(l)?;
        pointer::write(root, &to)?;
    }
    let name = live_name(&snap.live).map_or("-", ProfileName::as_str);
    Ok(Line {
        kind: NO_CAPACITY,
        key_kind: KEY_CREDIT_POINTED,
        text: format!(
            "ALERT: new launches use credit login {to} through the default pointer, \
             since a session runs in its folder; {name} stays in ~/.claude"
        ),
        stay: false,
    })
}

/// Ends the arrangement at the rotator's next move: a swap, or a stay on a
/// live login with room. An advisory ALERT is such a stay ([`Room::alert`]);
/// [`wanted`] never points in a cycle that ends in one. Clears the pointer only while it still names the
/// marked login, then the marker.
pub(super) fn end(
    ctx: &Ctx,
    l: &mut RotateLedger,
    outcome: CycleOutcome,
) -> Result<(), ProfileError> {
    if !matches!(outcome, CycleOutcome::Swapped | CycleOutcome::Stayed) {
        return Ok(());
    }
    let root = ctx.store.root();
    if ours(root, l).is_some() {
        pointer::clear(root)?;
    }
    l.credit_pointed = None;
    Ok(())
}

/// The default pointer's profile when it is the one this rotator wrote for
/// an in-use credit login, from a single read of the pointer, so the name
/// returned is the name that matched the marker. A recipe launch takes such
/// a pointer, though it skips one a person set (#3406): the rotator clears it
/// at its next move, so it is never a default the run's wait stays on. A
/// launch on it uses this name rather than reading the pointer again.
pub(in crate::commands::profile) fn rotator_pointed(root: &Path) -> Option<ProfileName> {
    let l = RotateState::new(root).load_ledger().ok().flatten()?;
    ours(root, &l)
}
