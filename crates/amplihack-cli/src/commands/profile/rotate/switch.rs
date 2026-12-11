//! `profile switch NAME` (issue #1691): moves NAME's login into `~/.claude`
//! with the rotator's own prelude (lock, recovery, identify), candidate
//! check and swap, then,
//! still under the lock, pins rotation to NAME, makes it the default and
//! records the switch as the ledger's last cycle, so the limit-resume hook
//! wakes sessions stopped before it. A refused switch is an error and
//! changes nothing: not the default, not the pin, not the ledger and not
//! the live login (issue #3732). A credit login with a running session
//! (issue #3769) moves nothing and writes no pin: only `.default` and the
//! switch record, so launches through the pointer use its folder directly.
//! `release` removes the pin and the default together, under the same lock,
//! for `profile switch --none`. Prints nothing,
//! never looks for `claude` and never starts the rotator; see "Rotate
//! switch" in docs/reference/profile-command.md.

use super::alert::clear_alert;
use super::cycle::{Ctx, prototype_guard};
use super::identify::{LiveId, Skip};
use super::ledger::{LastCycle, RotateState, SWITCHED, active_blocks};
use super::log::msg;
use super::observe::{Snap, live_alert_for};
use super::pin;
use super::platform_block;
use super::prelude::{Prelude, locked_prelude};
use super::settings;
use super::swap::{self, LOGIN_NOT_MOVABLE, NO_STORED_LOGIN_HINT, Source};
use super::switch_credit::{auto_switch_held, credit_session};
use super::{Released, TuneFlags};
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::{CREDS, State, exists, now};
use crate::commands::profile::kind::{self, Kind};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::pointer;
use crate::commands::profile::shared_dirs;
use crate::commands::profile::store::ProfileStore;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Switched {
    Moved {
        from: ProfileName,
        to: ProfileName,
    },
    AlreadyLive(ProfileName),
    /// Issue #3769: a credit login with a running session. Nothing moved and
    /// no pin was written; only the default pointer and the switch record.
    PointedOnly(ProfileName),
}

/// The login moved, but a write after the swap failed; `what` names it.
/// Rerunning the switch takes the already-live path and repeats the writes.
#[derive(Debug)]
pub struct AfterSwapFailure {
    pub what: &'static str,
    pub to: ProfileName,
    pub err: ProfileError,
}

/// A log or ALERT line as a refusal reason, without its prefix.
/// `RotateRefused` adds `swap refused: ` itself, so an ALERT that already
/// carries it loses it here.
fn reason_of(line: &str) -> String {
    let text = line.strip_prefix("ALERT: ").unwrap_or(line);
    let text = text.strip_prefix("swap refused: ").unwrap_or(text);
    text.strip_prefix("skip: ").unwrap_or(text).to_string()
}

fn refused(line: &str) -> ProfileError {
    ProfileError::RotateRefused(reason_of(line))
}

const GUIDED: &str = "~/.claude was logged in by hand; the next rotate cycle recovers or guides";

fn lock_busy() -> ProfileError {
    refused(msg::LOCK_BUSY)
}

/// Moves `name`'s login into `~/.claude` and pins rotation to it. Every
/// refusal is an error and writes nothing: lock busy, prototype,
/// inconsistent recovery, an unreadable ledger, a platform block on `name`
/// (issue #1700), `LiveUnusable`, a spend block, a candidate skip reason
/// (a running session included) and a swap refusal. `.default` is written
/// only after the switch has succeeded, with the pin and still under the
/// lock (issue #3732), so a refusal never leaves the default naming a login
/// that was not switched to. No refusal writes a pin, `.default`, a ledger
/// record or an ALERT; recovery of an interrupted swap may already have run
/// and stays done. Hand-change recovery (issue #1693) is left to the next
/// rotate cycle: a hand-changed login is refused here as `LiveUnusable`.
pub fn switch_live(
    store: &ProfileStore,
    home: &Path,
    name: &ProfileName,
) -> Result<Result<Switched, AfterSwapFailure>, ProfileError> {
    // Defaults only: a switch decides nothing, so no tuning applies.
    let s = settings::resolve(&TuneFlags::default(), None, &|_| None)?;
    // No re-read hook: the freshness gate (#1870) applies only to decisions.
    switch_in(Ctx::new(store.clone(), home.to_path_buf(), s), name)
}

/// [`switch_live`] on a context the caller built; tests set `ctx.scan`.
pub(super) fn switch_in(
    mut ctx: Ctx,
    name: &ProfileName,
) -> Result<Result<Switched, AfterSwapFailure>, ProfileError> {
    let store = &ctx.store.clone();
    let home = &ctx.home.clone();
    let (mut out, prelude) = locked_prelude(&mut ctx, false, false)?;
    // Issue #1700: a pinned API key that cannot work would hold the login
    // there, and `.default` would launch it directly, so a blocked key
    // refuses the whole switch and writes nothing.
    if !matches!(
        prelude,
        Prelude::LockBusy | Prelude::LedgerUnreadable { .. }
    ) {
        platform_blocked(&ctx.rs, store, home, name)?;
    }
    let (lock, first) = match prelude {
        Prelude::Ready { lock, first, .. } => (lock, *first),
        Prelude::LockBusy => return Err(lock_busy()),
        Prelude::AutoSwitchInconsistent => return Err(refused(msg::AUTO_SWITCH_INCONSISTENT)),
        Prelude::Inconsistent(reason) => return Err(refused(&msg::inconsistent(&reason))),
        Prelude::LedgerUnreadable { line } => return Err(refused(&line)),
        Prelude::LiveUnusable { line, .. } => return Err(refused(&line)),
        // Hand-change recovery is not asked for here, so this is not
        // reached; a hand change arrives as `LiveUnusable` (issue #1693).
        Prelude::Guided => return Err(ProfileError::RotateRefused(GUIDED.into())),
    };
    let source = match &first.live {
        LiveId::Known(live) if live == name => None,
        LiveId::Known(live) => Some(Source::Profile(live.clone())),
        LiveId::Adopt => Some(Source::Adopt),
        // The prelude already refuses these as `LiveUnusable`.
        other => {
            let line = live_alert_for(other, first.home_no_oauth)
                .map_or_else(|| msg::NO_LOGIN.to_string(), |a| a.1);
            return Err(refused(&line));
        }
    };
    // A pin stops every rotator move, so pinning an overflow profile whose
    // credits are known to be spent would hold the login where it cannot
    // work. Refused like a skip reason, for the already-live case too.
    if let Some(reason) = spend_blocked(&ctx.rs, &first, name)? {
        return Err(ProfileError::RotateRefused(reason));
    }
    let switched = match source {
        None => {
            out.emit(now(), &msg::switched_already_live(name));
            Switched::AlreadyLive(name.clone())
        }
        Some(_) if credit_session(&first, name) => {
            // Issue #3769: moving this login would log its session out, but
            // launches through the pointer use its folder directly. Only
            // the running-session refusal is lifted: the snapshot records
            // one skip per profile, session first, so auto-switch's hold on
            // this login is asked for here and still refuses.
            if let Some(reason) = auto_switch_held(store, &first, name)? {
                return Err(ProfileError::RotateRefused(reason));
            }
            out.emit(now(), &msg::switched_pointer_only(name));
            Switched::PointedOnly(name.clone())
        }
        Some(source) => {
            if let Some(reason) = not_a_candidate(store, &first, name) {
                return Err(ProfileError::RotateRefused(reason));
            }
            // A swap refusal changes nothing (see `swap::swap`), so it is
            // returned as it is, before the pin and the pointer.
            let from = swap::swap_with(
                store,
                &ctx.rs,
                home,
                source,
                name,
                now(),
                ctx.identity_reader(),
                Some(&first),
                // A hand switch is the person's choice: no organisation rule.
                None,
                ctx.exchange.as_ref(),
            )?;
            out.emit(now(), &msg::switched(&from, name));
            Switched::Moved {
                from,
                to: name.clone(),
            }
        }
    };
    // The switch has succeeded. Pin and pointer under the lock, so two
    // switches cannot leave them naming different profiles, and a refusal
    // above never reaches the pointer (issue #3732). Already live, nothing moved: a failure is a
    // plain error.
    let moved = matches!(switched, Switched::Moved { .. });
    let after = |what: &'static str, err: ProfileError| {
        if moved {
            Ok(Err(AfterSwapFailure {
                what,
                to: name.clone(),
                err,
            }))
        } else {
            Err(err)
        }
    };
    // Issue #3769: a pointer-only switch sets no pin. An earlier pin stays,
    // and `switch_live` prints it, so the hold is never kept silently.
    let pinned = !matches!(switched, Switched::PointedOnly(_));
    if pinned && let Err(err) = pin::write(&ctx.rs, name) {
        return after("rotation hold", err);
    }
    if let Err(err) = pointer::write(store.root(), name) {
        return after("default pointer", err);
    }
    if let Err(err) = record_switch(&ctx.rs) {
        return after("rotate ledger", err);
    }
    drop(lock);
    // Issue #1634: link the session dirs of both profiles, as a rotate swap
    // does, after the lock is released.
    if let Switched::Moved { from, to } = &switched {
        shared_dirs::ensure_for(store, to);
        shared_dirs::ensure_for(store, from);
    }
    Ok(Ok(switched))
}

/// Why the rotator would not swap to `name`, if it would not: the reason
/// `identify::candidates` recorded for it in the prelude's snapshot, taken
/// under the lock just before the swap. "Whatever the rotator refuses, the
/// switch refuses as well" (issue #1691): every skip reason refuses, the
/// `excluded` and `parked` ones included, so a switch never moves a login
/// that a running session, an auto-switch lease or a hosted login depends
/// on. When `/proc` cannot be scanned every profile counts as having a
/// running session, as it does for the rotator. The swap repeats the file
/// checks behind `no login` and `no account`.
pub(super) fn not_a_candidate(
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
pub(super) fn skip_refusal(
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
                format!(
                    "its sign-in ends at {}, within --sign-in-end-margin; sign in to it again",
                    crate::commands::profile::sign_in_end::utc(Some(*e))
                )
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

/// Why `name` may not be pinned for its spend, if it may not: it is an
/// overflow profile in the prelude's snapshot and the ledger holds an active
/// spend block for it (#1606). A ledger that cannot be read fails the
/// switch, since the blocks are then unknown.
pub(super) fn spend_blocked(
    rs: &RotateState,
    snap: &Snap,
    name: &ProfileName,
) -> Result<Option<String>, ProfileError> {
    if !snap.overflow.iter().any(|e| &e.name == name) {
        return Ok(None);
    }
    let Some(l) = rs.load_ledger()? else {
        return Ok(None);
    };
    Ok(active_blocks(&l, now())
        .get(name.as_str())
        .map(|b| msg::switch_spend_blocked(name, b.until)))
}

/// `PlatformBlocked` when `name` is an API-key profile and the API-key
/// block is active (issue #1700). One block covers every API-key profile,
/// since they share the one Claude Platform credential. A ledger that
/// cannot be read fails the switch, since the block is then unknown.
fn platform_blocked(
    rs: &RotateState,
    store: &ProfileStore,
    home: &Path,
    name: &ProfileName,
) -> Result<(), ProfileError> {
    if kind::kind_of(store, name, home) != Kind::Platform {
        return Ok(());
    }
    let Some(l) = rs.load_ledger()? else {
        return Ok(());
    };
    match platform_block::active(&l, now()) {
        Some(b) => Err(ProfileError::PlatformBlocked {
            name: name.to_string(),
            reason: b.reason.clone(),
            until: b.until,
        }),
        None => Ok(()),
    }
}

/// Records the switch as the ledger's last cycle: outcome
/// [`SWITCHED`], measured now, and no alert. The person chose this login, so
/// the limit-resume hook treats it as capacity measured at the switch: a
/// session stopped on a limit before now is woken, one stopped later is not.
/// Held cycles leave this record in place (`cycle.rs`).
fn record_switch(rs: &RotateState) -> Result<(), ProfileError> {
    let mut l = rs.load_ledger()?.unwrap_or_default();
    let t = now();
    clear_alert(&mut l);
    l.last_cycle = Some(LastCycle {
        at: t,
        measured_at: Some(t),
        outcome: SWITCHED.into(),
        overflow: None,
        live_room: None,
    });
    l.switch_reread = Some(t); // Issue #3774.
    rs.save_ledger(&l)
}

/// `profile switch --none`: under the rotate lock that `switch_live` holds
/// while it writes the pin and the default pointer, checks for and removes
/// both, so a concurrent switch either finishes first (and is undone) or
/// starts after (and stands), and neither is left behind. Issue
/// #3691: a busy lock is waited for with a blocking lock and no timer, never
/// refused. An error before the pin is removed leaves both files and says
/// the rotation hold is still in place; an error removing `.default` after
/// the pin is gone says so. Either way the command exits non-zero.
pub fn release(store: &ProfileStore) -> Result<Released, ProfileError> {
    let rs = RotateState::new(store.root());
    let held = |e: ProfileError| ProfileError::RotateReleaseFailed(e.to_string());
    prototype_guard(store.root()).map_err(held)?;
    let state = State::new(store.root()).map_err(held)?;
    let _lock = state.lock().map_err(held)?;
    // Issue #3774: the next cycle reads the live login again. Written
    // before the pin is removed, so a failed write leaves both files.
    let mut l = rs.load_ledger().map_err(held)?.unwrap_or_default();
    l.switch_reread = Some(now());
    rs.save_ledger(&l).map_err(held)?;
    // The pin first: when it cannot be removed, `.default` stays too.
    let pin = pin::clear(&rs).map_err(held)?;
    let default = pointer::exists(store.root());
    pointer::clear(store.root()).map_err(|e| ProfileError::RotateReleasePartial(e.to_string()))?;
    Ok(Released { pin, default })
}
