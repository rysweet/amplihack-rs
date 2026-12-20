//! Issue #3733: the live login is spent and the only usable credit login has
//! a session running from its own folder. A swap onto it stays refused, since
//! it would move that login file into `~/.claude` under the running session.
//! Instead the cycle points new launches at the credit login through the
//! default pointer, which moves no login file, and logs that in one line.
//!
//! The decision is taken from the cycle's facts ([`pointable`]): the live
//! login has no room, the overflow rule found no credit login it may take,
//! and exactly one credit login is kept out only by its running session.
//! That last fact is the overflow rule itself, run again with that login
//! treated as free: the pointer is written only when the rule would then
//! move onto it. So every overflow rule, the overflow wait included, applies
//! to the pointer exactly as it applies to a move onto a free credit login.
//! A credit login that has no room this cycle (a limit event, or a call on
//! it not accepted), an auto-switch hold, or a sign-in that has ended or
//! ends inside `--sign-in-end-margin` is not usable. Issue #3997 (R5): the
//! pointer is written only for a login whose accepted-call check
//! (`credit_entry`) was accepted in this cycle.
//!
//! The rotator acts only when no pointer exists, and records that it wrote
//! the pointer in a file beside it (`pointer::rotator`), never in the shared
//! rotate ledger, so a process of an earlier release that saves the ledger
//! cannot turn the rotator's pointer into a person's. The pointer is the
//! rotator's only while both files name the same login. `profile switch`
//! clears the record (`switch::record_switch`), so a pointer a person wrote
//! is never taken for the rotator's, even when it names the same login.
//!
//! The arrangement ends at the rotator's next move: a swap, or a stay on a
//! live login with room, read with no named model week counted (issue #3885).
//! Then the pointer is cleared if it still names that
//! login, and the record is cleared either way. It also ends in any alerting
//! cycle in which that login stops being pointable, for example when a
//! recipe step hands on a session, weekly or spend limit it met on the
//! pointed login (`step_block`). Any cycle in which a call on that login is
//! not accepted clears it too ([`end`]).
//!
//! Issue #3987: a pointer to the `--credit-fallback` login also ends at the
//! first cycle that no longer takes the fallback, with or without a move
//! ([`end`]).
//!
//! Nothing else ends it. A cycle held by an unreadable pin, a stay without a
//! fresh reading (`StayedUnread`) or a rotator that is not running leaves the
//! pointer in place; `profile rotate status` shows it and who wrote it. A
//! launch on it does not pin the credit login for its descendants
//! (`launch::command`), so nothing outlives the pointer.
//!
//! `profile switch --none` removes the pointer and the record together
//! (`switch_release::release`). It does not stop the rotator: while the case
//! still holds, the next alerting cycle finds no pointer and writes it again.
//! To keep new launches off the credit login, point them at another profile
//! with `profile switch <name>` or stop the rotator.
//!
//! A usage-limit wait on `~/.claude` that began before the pointer was
//! written ends when it appears (`limit_wait::fingerprint::Watch::credit_pointer`),
//! and its retry resolves the launch again, so a step already waiting on
//! the spent login moves to the credit login too.

use super::alert::NO_CAPACITY;
use super::capacity::Room;
use super::cycle::{Ctx, CycleOutcome};
use super::decide::target_msg::Line;
use super::decide::target_seen::Seen;
use super::decide::{Decision, Measured, Probed};
use super::identify::{Account, Skip, excluded_offline::local_account};
use super::log::Sink;
use super::observe::{Snap, affinity, live_name};
use super::overflow::OverflowInput;
use super::settings::Settings;
use super::sign_in_end::within_margin;
use super::switch_credit::{auto_switch_held, credit_session};
use crate::commands::profile::ProfileError;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::pointer::{self, rotator as writer};
use amplihack_utils::organisation_affinity::Affinity;
use std::path::Path;

/// The ALERT key kind of the line that replaces the cycle's ALERT while new
/// launches use the credit login.
pub const KEY_CREDIT_POINTED: &str = "no-capacity/credit-pointed";

/// The pointer's name when this rotator wrote it: the writer record and the
/// pointer name the same login. The pointer is read only when a record
/// exists, so a host the rotator never pointed reads one file.
fn ours(root: &Path) -> Result<Option<ProfileName>, ProfileError> {
    let Some(marked) = writer::read(root)? else {
        return Ok(None);
    };
    Ok(pointer::read(root)?.filter(|p| *p == marked))
}

/// [`ours`], with a record or pointer that cannot be read taken as not the
/// rotator's and said in one line on stderr, never silently.
fn ours_or_warn(root: &Path) -> Option<ProfileName> {
    ours(root).unwrap_or_else(|e| {
        eprintln!(
            "warning: the rotator's credit pointer record could not be read ({e}); \
             the default pointer is taken as a person's"
        );
        None
    })
}

/// Whether `name`'s sign-in has ended or ends inside the margin, by the end
/// time the snapshot read for it (a login a session runs in has one too).
fn sign_in_ending(s: &Settings, snap: &Snap, name: &ProfileName, now: i64) -> bool {
    snap.sign_in_ends
        .get(name.as_str())
        .is_some_and(|&end| end <= now || within_margin(s, end, now))
}

/// The one credit login new launches should use, decided on the cycle's own
/// facts in the decision step, for an ALERT decision only: exactly one
/// credit login is kept out only by its running session (room this cycle,
/// no auto-switch hold, its sign-in not ending), and the overflow rule, run
/// again with that login as a candidate that read nothing, moves onto it.
/// `None` otherwise, so two or more such logins give no pointer.
///
/// Issue #3885: the snapshot reads no account of a login a session runs in,
/// so the replay cannot tell that it is in another organisation. Its own
/// `.claude.json` says so here, with no request: a confirmed crossing that
/// `may_cross` does not allow gives no pointer, as it makes no move. An
/// organisation not stated there is not a crossing.
///
/// Issue #3987: `fallback` is the `--credit-fallback` login when the fallback
/// hook would have moved onto it but for its running session. It is pointed
/// at by the same checks, with no overflow replay (the hook has decided),
/// unless the overflow rule names another login: then neither is.
pub(super) fn pointable(
    ctx: &Ctx,
    snap: &Snap,
    facts: (&OverflowInput<'_>, &[Measured], &[bool]),
    (may_cross, fallback): (bool, Option<&ProfileName>),
    decision: &Decision,
) -> Result<Option<ProfileName>, ProfileError> {
    if *decision != Decision::Alert {
        return Ok(None);
    }
    let marked = overflow_pointable(ctx, snap, facts, may_cross)?;
    let named = match fallback {
        Some(n) if named_usable(ctx, snap, facts.0, may_cross, n)? => Some(n.clone()),
        _ => None,
    };
    Ok(match (marked, named) {
        (Some(a), Some(b)) if a != b => None,
        (a, b) => a.or(b),
    })
}

/// Issue #3987: the named fallback `n` is skipped only for a session
/// running in its folder, on a host whose process table the cycle can read
/// (`Snap::sees_sessions`; where it cannot, every profile is skipped as in
/// use, and none is pointed at), and passes the checks of [`overflow_pointable`]:
/// no limit event or declined call this cycle, no auto-switch hold, its
/// sign-in not ending, and no
/// confirmed organisation crossing that `may_cross` does not allow.
fn named_usable(
    ctx: &Ctx,
    snap: &Snap,
    input: &OverflowInput<'_>,
    may_cross: bool,
    n: &ProfileName,
) -> Result<bool, ProfileError> {
    // Issue #3988: a running session skips it only where no link can be
    // made; elsewhere the move onto it leaves a link.
    let running = (snap.skips.iter()).any(|(s, k)| s == n && *k == Skip::NoLink);
    Ok(snap.sees_sessions
        && running
        && !input.no_room.contains(n)
        && !sign_in_ending(input.settings, snap, n, input.now)
        && auto_switch_held(&ctx.store, snap, n)?.is_none()
        && (may_cross || !crossing(ctx, snap, n)))
}

/// The #3733 rule for credit logins marked overflow.
fn overflow_pointable(
    ctx: &Ctx,
    snap: &Snap,
    (input, measured, eligible): (&OverflowInput<'_>, &[Measured], &[bool]),
    may_cross: bool,
) -> Result<Option<ProfileName>, ProfileError> {
    let mut usable = Vec::new();
    for e in &snap.overflow {
        let n = &e.name;
        if credit_session(snap, n)
            && !input.no_room.contains(n)
            && !sign_in_ending(input.settings, snap, n, input.now)
            && auto_switch_held(&ctx.store, snap, n)?.is_none()
            && !usable.contains(n)
        {
            usable.push(n.clone());
        }
    }
    let [to] = &usable[..] else {
        return Ok(None);
    };
    let mut with: Vec<Measured> = measured.to_vec();
    with.push(Measured::new(to.clone(), &Probed::failed()));
    let mut ok = eligible.to_vec();
    ok.push(true);
    let free = OverflowInput {
        candidates: &with,
        ..*input
    };
    let v = affinity::decide(snap, &free, &with, &ok, may_cross);
    let moves = matches!(&v.decision, Decision::Swap { to: t, .. } if t == to);
    if !moves || (!may_cross && crossing(ctx, snap, to)) {
        return Ok(None);
    }
    Ok(Some(to.clone()))
}

/// Whether the login in `to`'s folder is, by the folder's own account file,
/// in another organisation than the live login.
fn crossing(ctx: &Ctx, snap: &Snap, to: &ProfileName) -> bool {
    let dir = ctx.store.verify_profile_dir(to).ok();
    let account = dir.and_then(|d| local_account(&d));
    let org = account.as_ref().and_then(Account::org);
    Affinity::between(snap.source_org(), org) == Affinity::Crossing
}

/// The login [`pointable`] named, while the live login has no room by
/// [`Room`]'s rule, that met no limit this cycle and whose call was
/// accepted in this cycle (issue #3997).
///
/// A live login read fresh below 100% has room ([`Room::Fresh`]): its ALERT
/// is advisory and the cycle is a stay, which [`end`] treats as the next
/// move, so no pointer is written for it. Issue #3885: `room` is the reading
/// as measured. The same test on the reading with no named model week counted
/// (`Seen::live_fresh`) has already been made: with that room the decision
/// gives no login in `Seen::credit_pointable`.
fn wanted((seen, room): (&Seen, Room)) -> Option<ProfileName> {
    let to = seen.credit_pointable.as_ref()?;
    let x = &seen.extra;
    let usable = x.accepted.contains_key(to) && !x.limited.contains_key(to);
    (room != Room::Fresh && usable).then(|| to.clone())
}

/// The ALERT-branch line of a real cycle. When [`wanted`] names a login and
/// the pointer is absent (or already this rotator's, naming that login), the
/// pointer names that login and the line says so. Otherwise `line` as given.
///
/// A pointer this rotator wrote whose login is no longer the wanted one is
/// cleared with its record in the same cycle, so new launches never stay
/// routed to a credit login that no longer answers while the cycle alerts.
pub(super) fn point(
    ctx: &Ctx,
    snap: &Snap,
    seen: (&Seen, Room),
    line: Line,
) -> Result<Line, ProfileError> {
    let root = ctx.store.root();
    let wanted = wanted(seen);
    let mut held = ours_or_warn(root);
    if held.is_some() && held != wanted {
        pointer::clear(root)?;
        writer::clear(root)?;
        held = None;
    }
    let Some(to) = wanted else {
        return Ok(line);
    };
    if held.is_none() {
        if pointer::exists(root) {
            return Ok(line);
        }
        // The record first: a pointer is never left that no record owns.
        writer::write(root, &to)?;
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
/// [`wanted`] never points in a cycle that ends in one. Issue #3885: so does
/// any cycle whose live login has that room with no named model week counted
/// (`fresh`, `Seen::live_fresh`), though the week at 100% makes the stay
/// [`CycleOutcome::StayedUnread`]. Issue #3997: so does any cycle in which
/// a call on the pointed login was not accepted (`Extra::declined`). Clears
/// the pointer only while it still names the recorded login, then the
/// record.
///
/// Issue #3987: a pointer to the `--credit-fallback` login lasts only while
/// the cycle wants it (`Seen::credit_pointable`). A stay on a live login
/// whose read failed is no move, but when a plan login has room, or the
/// evidence that the live login has none is gone, the hook no longer points,
/// and new launches go back to `~/.claude`. That end, outside a move, is
/// said in one line of the rotate log.
pub(super) fn end(
    ctx: &Ctx,
    (out, t): (&mut Sink, i64),
    outcome: CycleOutcome,
    seen: &Seen,
) -> Result<(), ProfileError> {
    let root = ctx.store.root();
    let moved = seen.live_fresh || matches!(outcome, CycleOutcome::Swapped | CycleOutcome::Stayed);
    let fallback = ctx.settings.credit_fallback;
    let unwanted = |h: &ProfileName| fallback.is(h) && seen.credit_pointable.as_ref() != Some(h);
    let declined = &seen.extra.declined;
    if !moved && fallback.name().is_none() && declined.is_empty() {
        return Ok(());
    }
    let held = ours_or_warn(root);
    let early = !moved && held.as_ref().is_some_and(unwanted);
    let refused = held.as_ref().is_some_and(|h| declined.contains(h));
    if !moved && !early && !refused {
        return Ok(());
    }
    if let Some(h) = &held {
        pointer::clear(root)?;
        if early {
            out.emit(t, &unwanted_line(h));
        }
    }
    writer::clear(root)
}

/// The rotate-log line for a pointer to the credit fallback `h` cleared in a
/// cycle that made no move.
fn unwanted_line(h: &ProfileName) -> String {
    format!(
        "credit pointer to {h} cleared: the cycle no longer takes the credit fallback; \
         new launches use ~/.claude"
    )
}

/// The default pointer's profile when it is the one this rotator wrote for
/// an in-use credit login, from a single read of the pointer, so the name
/// returned is the name that matched the record. A recipe launch takes such
/// a pointer, though it skips one a person set (#3406): the rotator clears it
/// at its next move, so it is never a default the run's wait stays on. A
/// launch on it uses this name rather than reading the pointer again. A
/// record or pointer that cannot be read is said on stderr.
pub(in crate::commands::profile) fn rotator_pointed(root: &Path) -> Option<ProfileName> {
    ours_or_warn(root)
}

/// The `credit pointer:` line of `profile rotate status`, from [`recorded`].
pub(in crate::commands::profile) fn status_line(root: &Path) -> Option<String> {
    match recorded(root) {
        Ok(n) => n.map(|n| {
            format!("credit pointer: {n} (written by the rotator; ends at its next move, or when the cycle no longer takes the credit fallback)")
        }),
        Err(e) => Some(format!("credit pointer: record unreadable ({e})")),
    }
}

/// The pointer's login when the writer record names it, for `profile rotate
/// status`: whether the pointer it shows is the rotator's, which ends by
/// itself. A record with no pointer, or naming another, is not reported.
pub(in crate::commands::profile) fn recorded(
    root: &Path,
) -> Result<Option<ProfileName>, ProfileError> {
    ours(root)
}
