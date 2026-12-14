//! Issue #3733: the live login is spent and the only usable credit login has
//! a session running from its own folder. A swap onto it stays refused, since
//! it would move that login file into `~/.claude` under the running session.
//! Instead the cycle points new launches at the credit login through the
//! default pointer, which moves no login file, and logs that in one line.
//!
//! The rotator acts only when no pointer exists, and names the login it
//! pointed at in the ledger (`credit_pointed`). It never changes a pointer a
//! person set. The arrangement ends at the rotator's next move: a swap, or a
//! stay on a live login with room. Then the pointer is cleared if it still
//! names that login, and the marker is cleared either way.

use super::alert::NO_CAPACITY;
use super::cycle::{Ctx, CycleOutcome};
use super::decide::Reading;
use super::decide::target_msg::{KEY_CREDIT_SESSION, Line};
use super::decide::target_seen::Seen;
use super::ledger::{RotateLedger, RotateState};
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
/// have no active spend block and no auto-switch hold.
fn usable_in_use(ctx: &Ctx, snap: &Snap) -> Result<Vec<ProfileName>, ProfileError> {
    let mut usable = Vec::new();
    for e in &snap.overflow {
        if credit_session(snap, &e.name)
            && spend_blocked(&ctx.rs, snap, &e.name)?.is_none()
            && auto_switch_held(&ctx.store, snap, &e.name)?.is_none()
            && !usable.contains(&e.name)
        {
            usable.push(e.name.clone());
        }
    }
    Ok(usable)
}

/// The ALERT-branch line of a real cycle. When `line` is the `session
/// running` ALERT, no credit login is otherwise available, the live login is
/// full or blocked, exactly one credit login is usable but in use, and the
/// pointer is absent (or already this rotator's, naming that login), the
/// pointer names that login and the line says so. Otherwise `line` as given.
pub(super) fn point(
    ctx: &Ctx,
    snap: &Snap,
    (live, seen): (&Reading, &Seen),
    l: &mut RotateLedger,
    line: Line,
) -> Result<Line, ProfileError> {
    let spent = full(live, &ctx.settings) || seen.live_blocked.is_some();
    if line.key_kind != KEY_CREDIT_SESSION || seen.credit_available || !spent {
        return Ok(line);
    }
    let root = ctx.store.root();
    let held = ours(root, l);
    if held.is_none() && pointer::exists(root) {
        return Ok(line);
    }
    let [to] = &usable_in_use(ctx, snap)?[..] else {
        return Ok(line);
    };
    match &held {
        Some(p) if p != to => return Ok(line),
        Some(_) => {}
        None => {
            // The marker first: a pointer is never left that no ledger owns.
            l.credit_pointed = Some(to.to_string());
            ctx.rs.save_ledger(l)?;
            pointer::write(root, to)?;
        }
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
/// live login with room. Clears the pointer only while it still names the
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

/// Whether the default pointer is the one this rotator wrote for an in-use
/// credit login. A recipe launch takes such a pointer, though it skips one a
/// person set (#3406): the rotator clears it at its next move, so it is
/// never a default the run's wait stays on.
pub(in crate::commands::profile) fn rotator_pointed(root: &Path) -> bool {
    RotateState::new(root)
        .load_ledger()
        .ok()
        .flatten()
        .is_some_and(|l| ours(root, &l).is_some())
}
