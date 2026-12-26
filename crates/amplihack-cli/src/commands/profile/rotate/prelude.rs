//! The locked start shared by a rotate cycle and `profile switch NAME`
//! (issue #1691): prototype check, lock, recovery of an interrupted
//! auto-switch or rotate swap, hand-change recovery (issue #1693), then who
//! is live. It writes no ALERT of its own; each caller decides what a result
//! other than `Ready` means. Hand-change recovery runs only for a rotate
//! cycle (`hand_change`): a switch must change nothing but `.default` when it
//! refuses, so it refuses a hand-changed login as `LiveUnusable` and leaves
//! recovery to the next cycle, which runs it before reading the ledger.

use super::cycle::{Ctx, LOCK_WAIT};
use super::handfix;
use super::handfix_msg::ledger_unreadable;
use super::identify::excluded_offline::local_only_dirs;
use super::identify::{LiveId, Skip};
use super::log::{Sink, msg, open_or_warn};
use super::observe::{Snap, live_alert, live_name, snapshot};
use super::overflow_record::log_ignored;
use super::seed;
use super::swap::RecoverOutcome;
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::{Lock, State, now, recover_auto_switch};
use crate::commands::profile::name::ProfileName;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

#[path = "live_refresh.rs"]
pub(super) mod live_refresh;
/// Issue #3157: the shared record of each rotator's live login.
#[path = "shared_live.rs"]
pub(super) mod shared_live;
#[cfg(test)]
#[path = "tests_issue_2820_cycle.rs"]
mod tests_issue_2820_cycle;
#[cfg(test)]
#[path = "tests_issue_3157.rs"]
mod tests_issue_3157;
#[cfg(test)]
#[path = "tests_issue_3495_cycle.rs"]
mod tests_issue_3495_cycle;
#[cfg(test)]
#[path = "tests_issue_3663_cycle.rs"]
mod tests_issue_3663_cycle;
#[cfg(test)]
#[path = "tests_issue_3691.rs"]
mod tests_issue_3691;
#[cfg(test)]
#[path = "tests_issue_3691_release.rs"]
pub(super) mod tests_issue_3691_release;
#[cfg(test)]
#[path = "tests_issue_3691_wait.rs"]
mod tests_issue_3691_wait;
#[cfg(test)]
#[path = "tests_issue_3707.rs"]
mod tests_issue_3707;
#[cfg(test)]
#[path = "tests_issue_3724_cycle.rs"]
mod tests_issue_3724_cycle;
#[cfg(test)]
#[path = "tests_issue_3734_cycle.rs"]
mod tests_issue_3734_cycle;
#[cfg(test)]
#[path = "tests_issue_3848.rs"]
mod tests_issue_3848;
#[cfg(test)]
#[path = "tests_issue_3879_cycle.rs"]
mod tests_issue_3879_cycle;

pub enum Prelude {
    /// Recovered and identified, the lock still held. The snapshot is boxed
    /// to keep the variants close in size.
    Ready {
        lock: Lock,
        state: State,
        first: Box<Snap>,
    },
    LockBusy,
    AutoSwitchInconsistent,
    Inconsistent(String),
    /// `~/.claude` holds no login, someone else's, or an ambiguous one.
    LiveUnusable {
        kind: &'static str,
        live: Option<ProfileName>,
        line: String,
    },
    /// Issue #1962: the rotate ledger cannot be read. The live login was
    /// refreshed and read; `line` is the stop, without `ALERT: `. Nothing may
    /// be saved over the ledger.
    LedgerUnreadable {
        line: String,
    },
    /// Issue #1693, rotate cycle only: `~/.claude` was logged in by hand and
    /// could not be recovered safely; the guidance is already in the log and
    /// the ledger.
    Guided,
}

/// Runs the prelude. The returned sink writes to the rotate log, and to stdout
/// if `stdout`. `hand_change`, set only by a cycle, runs its recovery (#1693).
pub fn locked_prelude(
    ctx: &mut Ctx,
    stdout: bool,
    hand_change: bool,
) -> Result<(Sink, Prelude), ProfileError> {
    ctx.identity_budget.begin(hand_change);
    ctx.limited.clear(); // Issue #3997: events count for the cycle that reads them.
    // Issue #3945: a swap's own reads may renew an expired login once, as
    // the snapshot's do; never in a read-only run.
    if !ctx.read_only {
        ctx.identity_budget
            .set_refresh(ctx.store.root(), ctx.refresh);
    }
    prototype_guard(ctx.store.root())?;
    ctx.rs.ensure()?;
    let log = open_or_warn(&ctx.rs.log, &ctx.rs.log1);
    let mut out = Sink::new(log, stdout, true);
    let state = State::new(ctx.store.root())?;

    let Some(lock) = state.try_lock(LOCK_WAIT)? else {
        return Ok((out, Prelude::LockBusy));
    };
    // Issue #3748: before any recovery, refresh or move of this cycle, so
    // only a change made outside amplihack can meet it.
    if hand_change {
        super::login_files::check(ctx, &mut out);
        super::sign_in_end_record::log_dropped(ctx, &mut out);
    }
    if let Err(e) = recover_auto_switch(&state) {
        if !matches!(e, ProfileError::AutoSwitchInvariant(_)) {
            return Err(e);
        }
        return Ok((out, Prelude::AutoSwitchInconsistent));
    }
    // Issue #2218: once per cycle, before any identity read: excluded
    // folders, and `~/.claude` when it holds an excluded login, are
    // identified from local files only, so no request carries their token.
    ctx.set_excluded_dirs(local_only_dirs(&ctx.store, &ctx.rs, &ctx.home)?);
    match super::recover::recover_with(&ctx.store, &ctx.rs, &ctx.home, ctx.identity_reader()) {
        Ok(RecoverOutcome::None) => {}
        Ok(RecoverOutcome::RolledBack { from, to }) => {
            out.emit(now(), &msg::recovered(false, &from, &to));
        }
        Ok(RecoverOutcome::RolledForward { from, to }) => {
            out.emit(now(), &msg::recovered(true, &from, &to));
        }
        Ok(RecoverOutcome::Inconsistent(reason))
        | Err(ProfileError::RotateInconsistent(reason)) => {
            return Ok((out, Prelude::Inconsistent(reason)));
        }
        Err(e) => return Err(e),
    }
    // Issue #3988: a link that follows a host login other than the
    // fallback's stops the cycle; one already gone ends its record.
    let link_steps = match super::swap_check::credit_link_guard::in_cycle(ctx, &mut out) {
        Ok(go) => go,
        Err(reason) => return Ok((out, Prelude::Inconsistent(reason))),
    };
    if link_steps {
        // A write in the linked fallback's folder goes to the host before
        // the live refresh reads the host file.
        super::swap_check::credit_link_back::in_cycle(ctx, &mut out);
        // Point 4: while the link stands, the host file is renewed before
        // the agent CLI's own window, so the renewal is made at the host.
        super::swap_check::credit_link_renew::in_cycle(ctx, &mut out);
    }
    // Issue #1753 (R1): after swap recovery, so no journal is pending, and
    // before anything reads the live login's identity, which never refreshes.
    live_refresh::refresh_expired_live(ctx, &mut out);
    // Issue #1962: only after the refresh, so the stop names a fresh reading.
    if let Err(e) = ctx.rs.load_ledger() {
        let line = ledger_stop(ctx, &e);
        return Ok((out, Prelude::LedgerUnreadable { line }));
    }
    // Issue #3997: limit events handed on since the last cycle count for this
    // cycle only. Their files go once it decides (`Ready`); an earlier exit
    // keeps them for the next cycle with one line, an error without one.
    let pending = if hand_change {
        super::step_block::handoff::read_pending(&ctx.rs, now(), &mut out)
    } else {
        Default::default()
    };
    // Issue #1693: after swap recovery, so the ledger it reads is settled,
    // and before the snapshot, so the snapshot reads the recovered ledger.
    // Issue #2218: not on local evidence alone, which may be stale.
    if hand_change
        && !ctx.home_local_only()
        && handfix::step(ctx, &state, &mut out, (ctx.now)())? == handfix::Step::Guided
    {
        super::login_files::settle(ctx, &mut out);
        pending.keep(now(), &mut out);
        return Ok((out, Prelude::Guided));
    }
    let live_dir = ctx.home.join(".claude");
    let before = super::needs_sign_in::Login::at(&live_dir);
    let parked = super::needs_sign_in::parked_files(&ctx.store)?;
    let first = snapshot(ctx, &state)?;
    super::needs_sign_in::record_ended(&ctx.rs, &live_dir, before, first.identity_cause)?;
    super::needs_sign_in::record_parked_ended(
        &ctx.rs,
        &ctx.store,
        parked,
        &first.candidate_refusals,
    )?;
    log_skips(ctx, &mut out, &first);
    super::token_reports::report(ctx, &mut out, &first);
    for (name, cause) in first
        .candidate_refusals
        .iter()
        .filter(|(_, cause)| *cause != crate::commands::profile::usage_direct::reason::NO_TOKEN)
    {
        out.emit(now(), &refusal_alert(ctx, name, cause));
    }
    // Issue #1962: a rotate cycle only; `profile switch` never seeds.
    // Issue #2218: no record is seeded for an excluded login.
    let seeded = if hand_change && !ctx.home_local_only() {
        seed::in_cycle(ctx, &state, &first, &mut out)
    } else {
        None
    };
    // Issue #3748: this cycle's own writes are the next cycle's start.
    if hand_change {
        super::login_files::settle(ctx, &mut out);
    }
    if let Some(line) = seeded {
        let live = live_name(&first.live).cloned();
        let kind = seed::SAME_ACCOUNT;
        pending.keep(now(), &mut out);
        return Ok((out, Prelude::LiveUnusable { kind, live, line }));
    }
    let fill = !hand_change && first.live == LiveId::NoLogin; // Issue #4137.
    if let Some((kind, line)) = live_alert(&first).filter(|_| !fill) {
        let kind = if super::token_reports::live_missing(&first) {
            super::token_reports::LIVE_MISSING
        } else {
            kind
        };
        let live = live_name(&first.live).cloned();
        pending.keep(now(), &mut out);
        return Ok((out, Prelude::LiveUnusable { kind, live, line }));
    }
    ctx.limited = pending.consume(&ctx.rs, now(), &mut out);
    let first = Box::new(first);
    Ok((out, Prelude::Ready { lock, state, first }))
}

/// The stop for an unreadable rotate ledger, with a fresh reading of
/// `~/.claude` and, when the load refused a field, which one (issue #1947).
/// Shared with `--dry-run`, which runs it without a refresh.
pub(super) fn ledger_stop(ctx: &Ctx, load: &ProfileError) -> String {
    let read = ctx.identity_reader().oauth(&ctx.home.join(".claude"));
    let cause = match read {
        Ok(_) => LIVE_READABLE,
        Err(cause) => cause,
    };
    ledger_unreadable(super::ledger::refused_field(load), cause)
}

/// The live-identity part of [`ledger_stop`] when `~/.claude` could be read.
const LIVE_READABLE: &str = "readable";

/// The alert for a candidate whose identity read failed for `cause`. Issue
/// #2378: a login only a fresh sign-in can renew gets its own alert, giving
/// the check that failed, its reason and the `expiresAt` its own record
/// shows, in UTC. Issue #3748: when this cycle's renewal of the folder was
/// refused, the answer's `error` value (when one was kept) and the UTC time
/// of the refusal come before the expiry. No token and nothing else of the
/// server's answer is in it.
fn refusal_alert(ctx: &Ctx, name: &ProfileName, cause: &str) -> String {
    use crate::commands::profile::usage_direct::{self, reason};
    if !reason::needs_sign_in(cause) {
        return format!("ALERT: trusted login identity unavailable for profile {name}: {cause}");
    }
    let dir = ctx.store.verify_profile_dir(name).ok();
    let refused = dir
        .as_deref()
        .and_then(|d| ctx.identity_budget.renewal_rejection(d));
    let refused = live_refresh::rejection_parts(refused.as_ref());
    let expiry = dir
        .and_then(|dir| usage_direct::recorded_expiry(&dir))
        .and_then(chrono::DateTime::from_timestamp_millis)
        .map_or_else(
            || "none recorded".to_string(),
            |at| at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        );
    format!(
        "ALERT: profile {name} needs sign-in: identity read: {cause}{refused}; expiresAt {expiry}"
    )
}

/// Logs the skipped profiles and the ignored prototype ledger when they
/// differ from what this process last logged, and each API-key profile
/// ignored in `overflow=` once per process.
fn log_skips(ctx: &mut Ctx, out: &mut Sink, snap: &Snap) {
    let t = now();
    log_ignored(out, snap, t);
    if snap.proto != ctx.last_proto {
        if let Some(reason) = snap.proto {
            out.emit(t, &format!("skip: prototype ledger ignored ({reason})"));
        }
        ctx.last_proto = snap.proto;
    }
    let skips: Vec<_> = snap
        .skips
        .iter()
        .filter(|(_, s)| *s != Skip::Live)
        .cloned()
        .collect();
    if ctx.last_skips.as_ref() != Some(&skips) {
        // Issue #3988: where a link can be made, an unread process table
        // keeps nothing out, so the line would be false.
        if !snap.sees_sessions && snap.link_unavailable.is_some() {
            out.emit(t, msg::NO_LIVENESS);
        }
        for (n, s) in skips
            .iter()
            .filter(|(_, s)| snap.sees_sessions || *s != Skip::NoLink)
        {
            out.emit(t, &format!("skip: {n} ({})", s.as_str()));
            if *s == Skip::SignInEnd
                && let Some(line) = super::sign_in_end::skip_line(n, snap)
            {
                out.emit(t, &line); // Issue #3750.
            }
            if let Some(why) = snap.link_unavailable.filter(|_| *s == Skip::NoLink) {
                out.emit(
                    t,
                    &super::swap_check::credit_link_words::not_used(n.as_str(), why),
                );
            }
        }
        ctx.last_skips = Some(skips);
    }
    // Issue #2820: from the cycle's first snapshot only, never from
    // revalidation, and once for each process.
    ctx.note_unreadable(out, t, msg::unreadable_lines(&snap.unreadable));
    // Issue #3495: the process that holds each profile skipped as `link not
    // possible` (a session runs in it), once for each change of that process.
    let running = snap.skips.iter().filter(|(_, s)| *s == Skip::NoLink);
    let counters = running.filter_map(|(n, _)| snap.counted.get(n.as_str()).map(|c| (n, c)));
    ctx.note_counted(
        out,
        t,
        counters.map(|(n, c)| msg::counted_line(n, c)).collect(),
    );
}

/// Issue #3750: releases the lock step 3 took, then runs `claude auth
/// status` for each login with no cache entry for its login file
/// (`sign_in_end::read_unlocked`), so no `claude` runs under the lock. Logs
/// each candidate that left out, after the first snapshot's skips were
/// logged, and adds it to what this process last logged.
pub(super) fn unlock_and_read_sign_in_ends(
    ctx: &mut Ctx,
    out: &mut Sink,
    snap: &mut Snap,
    lock: Lock,
) {
    drop(lock);
    let names = super::sign_in_end::read_unlocked(ctx, out, snap);
    let t = now();
    for n in &names {
        let skip = (n.clone(), Skip::SignInEnd);
        if ctx.last_skips.as_ref().is_some_and(|s| s.contains(&skip)) {
            continue;
        }
        out.emit(t, &format!("skip: {n} ({})", Skip::SignInEnd.as_str()));
        if let Some(line) = super::sign_in_end::skip_line(n, snap) {
            out.emit(t, &line);
        }
        ctx.last_skips.get_or_insert_with(Vec::new).push(skip);
    }
}

/// Fails with `RotatePrototypeRunning` while the external rotator holds
/// `<root>/.rotator/lock`. Opens it read-only without following a symlink,
/// creating it or blocking on a FIFO, and releases the lock at once.
pub fn prototype_guard(root: &Path) -> Result<(), ProfileError> {
    use fs4::fs_std::FileExt;
    let path = root.join(".rotator").join("lock");
    let refuse = || ProfileError::RotateRefused(".rotator/lock is not a regular file".into());
    let file = match std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(&path)
    {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(_) => return Err(refuse()),
    };
    if !file.metadata().is_ok_and(|m| m.is_file()) {
        return Err(refuse());
    }
    match FileExt::try_lock_exclusive(&file) {
        Ok(true) => Ok(()),
        Ok(false) => Err(ProfileError::RotatePrototypeRunning),
        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
            Err(ProfileError::RotatePrototypeRunning)
        }
        Err(e) => Err(e.into()),
    }
}
