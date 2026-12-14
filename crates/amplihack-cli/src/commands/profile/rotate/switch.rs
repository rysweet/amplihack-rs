//! `profile switch NAME` (issue #1691): moves NAME's login into `~/.claude`
//! with the rotator's own prelude (lock, recovery, identify), candidate
//! check and swap, then,
//! still under the lock, pins rotation to NAME, makes it the default and
//! records the switch as the ledger's last cycle and, when a login moved,
//! writes the swap record (issue #3771), so the limit-resume hook wakes
//! sessions stopped before it. A refused switch is an error and
//! changes nothing: not the default, not the pin, not the ledger and not
//! the live login (issue #3732). A credit login with a running session
//! (issue #3769) moves nothing and writes no pin: only `.default` and the
//! switch record, so launches through the pointer use its folder directly.
//! `release` removes the pin and the default together, under the same lock,
//! for `profile switch --none`. Prints nothing to stdout and never starts
//! the rotator. Issue #3812: when the cache holds no sign-in end for NAME, the
//! switch runs `claude auth status` once for NAME's parked login, through
//! the rotator's reader and before it takes the lock, so a passed end is
//! refused whether or not it was cached. A read that gives no end is
//! reported on stderr and in the log with its cause; see "Rotate switch" in
//! docs/reference/profile-command.md.

use super::TuneFlags;
use super::alert::clear_alert;
use super::cycle::Ctx;
use super::identify::LiveId;
use super::ledger::{LastCycle, RotateState, SWITCHED, active_blocks};
use super::log::msg;
use super::observe::{Snap, live_alert_for};
use super::pin;
use super::platform_block;
use super::prelude::{Prelude, locked_prelude};
use super::settings;
use super::sign_in_end::leave_out;
use super::swap::{self, Source};
use super::swap_record;
use super::switch_credit::{auto_switch_held, credit_session};
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::now;
use crate::commands::profile::kind::{self, Kind};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::pointer;
use crate::commands::profile::shared_dirs;
use crate::commands::profile::sign_in_end::{self as end_read, Cause, Claude, Place, Reader};
use crate::commands::profile::store::ProfileStore;
use std::path::Path;

#[path = "switch_release.rs"]
mod switch_release;
pub use switch_release::release;

#[path = "switch_refusal.rs"]
mod refusal;
pub(super) use refusal::{not_a_candidate, skip_refusal};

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
///
/// `claude` reads `name`'s sign-in end when none is cached (issue #3812).
/// Only the command entry point passes [`Claude::Host`]; tests pass
/// [`Claude::CacheOnly`] or a stand-in, so no test starts the host's
/// `claude`.
pub(crate) fn switch_live(
    store: &ProfileStore,
    home: &Path,
    name: &ProfileName,
    claude: Claude,
) -> Result<Result<Switched, AfterSwapFailure>, ProfileError> {
    // Defaults only: a switch decides nothing, so no tuning applies.
    let s = settings::resolve(&TuneFlags::default(), None, &|_| None)?;
    // No re-read hook: the freshness gate (#1870) applies only to decisions.
    let mut ctx = Ctx::new(store.clone(), home.to_path_buf(), s);
    ctx.sign_in_claude = claude;
    switch_in(ctx, name)
}

/// Issue #3812: `name`'s sign-in end, read before the lock through the
/// rotator's reader and cache. A cache hit runs nothing. Nothing is read
/// in a cache-only or read-only context. The lines are for the switch's
/// log: a read that gave no end (with its cause, so "not checked" is told
/// apart from "checked, not passed") and the cache's save failure.
fn read_end(ctx: &Ctx, name: &ProfileName) -> (Option<i64>, Vec<String>) {
    if ctx.sign_in_claude == Claude::CacheOnly || ctx.read_only {
        return (None, Vec::new());
    }
    let claude = ctx.sign_in_claude.clone();
    let mut reader = Reader::new(&ctx.store, &ctx.home, claude, end_read::timeout());
    let read = reader.end(name, Place::Parked);
    let mut lines = Vec::new();
    if read.end.is_none() {
        lines.push(unread_line(name, read.cause.map(Cause::text)));
    }
    lines.extend(reader.save().err());
    (read.end, lines)
}

/// The line for a sign-in end the switch could not read: the switch goes
/// on without the end check, and says so.
pub(super) fn unread_line(name: &ProfileName, cause: Option<&str>) -> String {
    format!(
        "switch {name}: sign-in end not read: {}; the end was not checked",
        cause.unwrap_or("no end reported")
    )
}

/// [`switch_live`] on a context the caller built; tests set `ctx.scan`.
pub(super) fn switch_in(
    mut ctx: Ctx,
    name: &ProfileName,
) -> Result<Result<Switched, AfterSwapFailure>, ProfileError> {
    let store = &ctx.store.clone();
    let home = &ctx.home.clone();
    // No `claude` runs under the lock, so the end is read first.
    let (end, read_lines) = read_end(&ctx, name);
    let (mut out, prelude) = locked_prelude(&mut ctx, false, false)?;
    for line in &read_lines {
        // The person running the switch sees these too, not only the log.
        eprintln!("warning: {line}");
        out.emit(now(), line);
    }
    // Issue #1700: a pinned API key that cannot work would hold the login
    // there, and `.default` would launch it directly, so a blocked key
    // refuses the whole switch and writes nothing.
    if !matches!(
        prelude,
        Prelude::LockBusy | Prelude::LedgerUnreadable { .. }
    ) {
        platform_blocked(&ctx.rs, store, home, name)?;
    }
    let (lock, mut first) = match prelude {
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
    // Issue #3812: an end the cache lacked is merged into the snapshot, so
    // the candidate check below refuses a passed end. A cached end wins.
    if let Some(end) = end
        && !first.sign_in_ends.contains_key(name.as_str())
    {
        first.sign_in_ends.insert(name.to_string(), end);
        let Snap {
            sign_in_ends,
            candidates,
            skips,
            ..
        } = &mut first;
        leave_out(&ctx.settings, sign_in_ends, now(), candidates, skips);
    }
    let source = match &first.live {
        LiveId::Known(live) if live == name && first.ended_owner.is_some() => {
            return Err(refused(&format!(
                "profile {name} sign-in ended; choose an eligible target"
            )));
        }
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
                // A hand switch is the person's choice: no organisation rule,
                // and no account-move choice held for Claude Code.
                swap::Mover::Hand,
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
    // Issue #3771: the limit-resume hook wakes only on the swap record, so
    // a moved login writes one, still under the lock. A failure is one log
    // line; the switch stands.
    if let Switched::Moved { from, to } = &switched {
        let tier = first
            .overflow
            .iter()
            .find(|e| &e.name == to)
            .map(|e| e.tier);
        swap_record::after_switch(
            &ctx.rs,
            &mut out,
            from,
            to,
            now(),
            tier,
            ctx.settings.week_at,
        );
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

#[cfg(all(test, unix))]
#[path = "tests_issue_3771_switch.rs"]
mod tests_issue_3771_switch;

#[cfg(all(test, unix))]
#[path = "tests_issue_3808_switch.rs"]
mod tests_issue_3808_switch;
