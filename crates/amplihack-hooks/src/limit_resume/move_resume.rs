//! `amplihack-hooks move-resume` (issue #3777): a `Stop` hook, registered
//! with `asyncRewake: true` beside `limit-resume`, that goes on with a
//! Claude Code session a rotator login move stopped.
//!
//! Claude Code refuses to send a turn for a session another account
//! started. It prints `This session belongs to another account, so nothing
//! was sent.` and, when the session goes on, shows the account-change
//! menu. Which hook event, if any, Claude Code raises for that refused turn
//! has not been observed: the stand-in run never reached the refusal. This
//! hook runs on `Stop` on the assumption that the refused turn ends like
//! any other turn; if it raises neither `Stop` nor `StopFailure`, only a
//! hook already waiting from the turn before sees the move.
//!
//! The hook acts only on the rotator's own moves ([`qualifies`]): between
//! plan logins, and (issue #3851) to or from a credit login. It never acts
//! on a hand `profile switch`, an API-key move, or a move from before the
//! session's last prompt that no earlier hook saw. Who made the move, and
//! between which logins, is read from the swap record's `rotator_plan_move`
//! or `rotator_credit_move`, which the rotator writes with the move, so a
//! move stays qualified while later quiet cycles overwrite the ledger's
//! last cycle.
//!
//! Order: auto-switch on, a `Stop` payload with a usable session id, no
//! `stop_hook_active`, an interactive session ([`Deps::session_interactive`],
//! issue #3791; otherwise `watch-lost` with [`NOT_INTERACTIVE`] at once,
//! since print mode does not exit while this hook waits), a rotator that
//! runs. It takes any move an earlier
//! hook deferred for the session
//! ([`take_deferred_move`](super::guard::GuardStore::take_deferred_move)),
//! arms the same watches as `limit-resume` and reads the swap record once.
//! A record that qualifies is acted on at once; otherwise the hook waits,
//! in [`Deps::wait_event`], for the next record, a prompt in the session
//! (it moved on), a newer move-resume hook for the session (`moved-on`
//! with [`SUPERSEDED`]), the session's exit or `MAX_WAIT`. It never
//! sleeps, retries or polls. It does not arm while no more than
//! [`INOTIFY_RESERVE`] inotify instances are free for the user
//! ([`Deps::inotify_free`]), or while they cannot be counted, and logs
//! `watch-lost` with [`INOTIFY_LOW`] or [`INOTIFY_UNKNOWN`]: every waiting
//! hook holds one instance, and the kernel's limit is per user, so this
//! bounds the waiters of every session on the host together. Before
//! arming it names itself the session's
//! waiter ([`claim_waiter`](super::guard::GuardStore::claim_waiter)), so
//! at most one hook per session waits, whether or not a typed prompt
//! started the turn.
//!
//! On a qualifying move it proves its pane ([`Deps::pane_check`]), takes
//! one capture ([`Deps::move_screen`]) and takes at most one step:
//!
//! * `nothing was sent`: the resume keys.
//! * the account-change menu with `Continue, and don't ask again` the
//!   selected line: Enter.
//!
//! Then it ends. No event between steps has been shown: that answering the
//! menu raises `UserPromptSubmit` is not known, and a tmux `alert-activity`
//! hook, tried with stand-in output (`scripts/probe-tmux-activity-hook.sh`),
//! is raised per window, at most once for a window in a detached session
//! until a client selects it, and per screen only for the window a client
//! shows with `activity-action any`. So, as the owner's ruling
//! requires, no later step is taken: the confirm screen that follows the
//! menu, and a menu whose cursor is on another line, wait for a person.
//! Enter is never sent to a menu whose selected line is another option,
//! `Exit Claude Code` included, and no key moves the cursor.
//!
//! A qualifying move whose capture shows none of the move screens, which
//! is what a session idle at its prompt shows, is deferred for the
//! session ([`defer_move`](super::guard::GuardStore::defer_move)) and
//! logged `not-resumed` with [`MOVE_DEFERRED`]. The session's next hook, which starts when the turn
//! after that prompt ends, takes the deferral and counts the move as inside
//! its turn, so a move made while the session was idle is answered when
//! the next prompt is refused, however many rotator cycles have run since:
//! the record, not the ledger's last cycle, says the rotator made the move.
//! A hook that takes a deferral and finds on its first read that the move
//! no longer qualifies (its login is no longer live, or a newer record
//! replaced it) logs `not-resumed` with [`DEFERRAL_DROPPED`] and waits as
//! for any turn. A move is deferred once: when the hook that
//! took it also finds none of the move screens, it logs
//! `screen-unrecognised` with `screen-unknown` and the move is not offered
//! again. Any other screen gets no keys and `screen-unrecognised` with a
//! fixed `detail`.
//!
//! The path claims the move with
//! [`commit`](super::guard::GuardStore::commit) under its own key
//! ([`move_event_key`]) before the keys and releases it when they fail. It writes no limit, ledger, no-room or model record, and it
//! always exits 0: it never wakes the session with exit 2. Nothing from the
//! pane, the payload or a login file is logged.

use super::decide::{move_event_key, session_id_ok, session_key};
use super::keys::SCREEN_UNKNOWN;
use super::keys::{Key, Pane, PaneCheck, RESUME_KEYS};
use super::log::LogEntry;
use super::move_screen::{CONFIRM_UNPROVEN, MoveScreen, SELECTION_UNPROVEN};
use super::{Deps, Event, LOG_KEY_CHARS, LogFailed, NO_PANE, Outcome, gate_line, record};
use amplihack_types::HookInput;
use amplihack_utils::rotator_status::swap_record::{API_KEY_TIER, SwapRecord};
use amplihack_utils::rotator_status::{CycleStatus, MAX_WAIT};
use amplihack_utils::secure_files::read_bounded;
use std::cell::Cell;
use std::io::{Read, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};

/// `detail` for keys sent to the account-change menu.
pub const MENU_ANSWERED: &str = "menu-answered";
/// `detail` of `not-resumed` for a qualifying move whose capture showed none
/// of the move screens: the move is deferred to the session's next hook.
pub const MOVE_DEFERRED: &str = "move-deferred";
/// `detail` of `not-resumed` for a hook that took a deferred move and
/// found, on its first read, no record that still qualifies: the login the
/// move made live is no longer live, or the record was replaced. The hook
/// then waits as for any turn; this line is what says the deferral ended.
pub const DEFERRAL_DROPPED: &str = "deferral-dropped";
/// `detail` of `moved-on` for a waiting hook that a newer move-resume hook
/// for the same session replaced: at most one hook per session waits.
pub const SUPERSEDED: &str = "superseded";
/// `detail` of `watch-lost` for a hook that did not arm because no more
/// than [`INOTIFY_RESERVE`] inotify instances were free for this user.
pub const INOTIFY_LOW: &str = "inotify-reserve";
/// `detail` of `watch-lost` for a hook that did not arm because the free
/// inotify instances could not be counted.
pub const INOTIFY_UNKNOWN: &str = "inotify-unknown";
/// `detail` of `watch-lost` for a hook that ended at once because the
/// Claude Code session that ran it is not interactive, or its kind could
/// not be read (issue #3791). Both `move-resume` and `limit-resume` log it.
pub const NOT_INTERACTIVE: &str = "not-interactive";

/// The inotify instances left for other programs of the same user. A
/// `move-resume` hook arms only while more than this many are free
/// ([`Deps::inotify_free`]), so the waiting hooks of every session on the
/// host together never take the last ones, and other programs do not fail
/// with `EMFILE` because of them. With the common limit of 128, at most 96
/// instances are in use when a hook arms. The count is read once per hook,
/// so hooks that start at the same moment can each see the same room; the
/// reserve is the margin for that.
pub const INOTIFY_RESERVE: u64 = 32;

/// Whether `r`, with the ledger's last cycle `cycle` read at the same
/// moment, is the rotator's own move inside this session's turn: a real
/// move the rotator's cycle recorded either as between plan logins
/// (`rotator_plan_move`, with no overflow login on either side) or, issue
/// #3851, as to or from a credit login (`rotator_credit_move`, onto a plan
/// login or a credit login, never the API-key tier). Neither field is
/// written by a hand `profile switch` or for an API-key login on either
/// side. The ledger must still show the record's login live and not as an
/// API-key login, and the move must be made at or after `since` (the
/// session's last prompt, the hook's start, or a deferred move's time),
/// after the session's last resume, and not in the future.
///
/// The record decides who moved and between which logins, not the last
/// cycle's outcome: the rotator rewrites the last cycle every interval, so
/// a quiet cycle after the move (`stayed`) would otherwise hide a move
/// that a deferred or long turn has yet to answer. The cycle is read only
/// for which login is live now, which a quiet cycle leaves as it was.
pub fn qualifies(
    r: &SwapRecord,
    cycle: Option<&CycleStatus>,
    since: i64,
    last_resume: Option<i64>,
    now: i64,
) -> bool {
    let Some(c) = cycle else {
        return false;
    };
    let plan = r.rotator_plan_move && r.overflow.is_none() && !c.on_overflow();
    let credit = r.rotator_credit_move && r.overflow.is_none_or(|o| o.tier < API_KEY_TIER);
    (plan || credit)
        && r.from_login != r.live_login
        && c.live.as_deref() == Some(r.live_login.as_str())
        && !c.platform_live
        && r.swapped_at >= since
        && last_resume.is_none_or(|t| r.swapped_at > t)
        && r.swapped_at <= now
}

/// What the one step sends, and the `detail` its line carries.
enum Step {
    Keys(&'static [Key], Option<&'static str>),
    End(Outcome, Option<&'static str>),
    /// None of the move screens: the session is not at a refusal now.
    Defer,
}

/// The step for `screen`; `redeferred` is whether the move was already
/// deferred to this hook, which then does not defer it again.
fn step(screen: MoveScreen, redeferred: bool) -> Step {
    const ENTER: &[Key] = &[Key::Enter];
    match screen {
        MoveScreen::NothingSent => Step::Keys(&RESUME_KEYS, None),
        MoveScreen::MenuDontAskSelected => Step::Keys(ENTER, Some(MENU_ANSWERED)),
        MoveScreen::MenuSelectionUnproven => {
            Step::End(Outcome::ScreenUnrecognised, Some(SELECTION_UNPROVEN))
        }
        MoveScreen::Confirm => Step::End(Outcome::ScreenUnrecognised, Some(CONFIRM_UNPROVEN)),
        MoveScreen::Unrecognised(SCREEN_UNKNOWN) if !redeferred => Step::Defer,
        MoveScreen::Unrecognised(reason) => Step::End(Outcome::ScreenUnrecognised, Some(reason)),
    }
}

/// Decides one `move-resume` invocation. The outcome is for the log and
/// tests; the exit code is always 0.
pub fn run_with<D: Deps + ?Sized>(input: &HookInput, deps: &mut D, failed: &LogFailed) -> Outcome {
    let enabled = deps.auto_switch_on();
    let (session_id, stop_hook_active) = match input {
        HookInput::Stop {
            session_id,
            stop_hook_active,
            ..
        } => (session_id.as_deref(), *stop_hook_active == Some(true)),
        _ => (None, false),
    };
    let gate_exit = if !enabled {
        Some(Outcome::Disabled)
    } else if !matches!(input, HookInput::Stop { .. }) {
        Some(Outcome::NotLimit)
    } else if !session_id_ok(session_id) {
        Some(Outcome::BadSessionId)
    } else {
        None
    };
    if let Some(outcome) = gate_exit {
        let now = deps.now();
        record(
            deps,
            now,
            &gate_line(session_id, outcome, String::new()),
            failed,
        );
        return outcome;
    }
    let session_id = session_id.unwrap_or_default();
    let session = session_key(session_id);
    let start = deps.now();
    let first = deps.read_cycle(start);
    let event: Cell<Option<String>> = Cell::new(None);
    let line = |deps: &mut D,
                now: i64,
                outcome: Outcome,
                r: Option<&SwapRecord>,
                pane: Option<&Pane>,
                keys_sent: Option<u8>,
                detail: Option<&str>| {
        let ev = event.take();
        let entry = LogEntry {
            session: session[..LOG_KEY_CHARS].to_string(),
            event: ev
                .as_deref()
                .map_or("-".to_string(), |e| e[..LOG_KEY_CHARS].to_string()),
            outcome,
            live: first.as_ref().and_then(|s| s.live.clone()),
            cycle: first.as_ref().and_then(|s| s.outcome.clone()),
            swap_seq: r.map(|r| r.seq),
            swap_live: r.map(|r| r.live_login.clone()),
            pane: pane.map(Pane::log_tag),
            keys_sent,
            resumes: None,
            detail: detail.map(str::to_string),
            error: String::new(),
        };
        event.set(ev);
        record(deps, now, &entry, failed);
        outcome
    };
    let end =
        |deps: &mut D, now: i64, outcome: Outcome| line(deps, now, outcome, None, None, None, None);

    if stop_hook_active {
        return end(deps, start, Outcome::StopHookActive);
    }
    // Issue #3791: print mode does not exit while this hook waits.
    if !deps.session_interactive() {
        return line(
            deps,
            start,
            Outcome::WatchLost,
            None,
            None,
            None,
            Some(NOT_INTERACTIVE),
        );
    }
    if deps.rotator_down(start) {
        return end(deps, start, Outcome::RotatorDown);
    }
    if deps.guard().prepare(start).is_err() {
        return end(deps, start, Outcome::GuardFailed);
    }
    let (Ok(last_resume), Ok(prompted), Ok(deferred)) = (
        deps.guard().last_resume(&session),
        deps.guard().prompted_at(&session),
        deps.guard().take_deferred_move(&session),
    ) else {
        return end(deps, start, Outcome::GuardFailed);
    };
    // The turn began at the session's last prompt; without a marker only a
    // move made after this hook started is known to fall after it. A move
    // an earlier hook saw while the session was idle counts as inside this
    // turn: the prompt that began it is the first the move could refuse.
    let since = prompted.filter(|&t| t <= start).unwrap_or(start);
    let since = deferred.filter(|&d| d < since).unwrap_or(since);
    // One waiting hook per session. A turn that starts without a typed
    // prompt (an `asyncRewake` wake, for one) writes no prompt marker, so
    // the hook from the turn before would otherwise go on waiting beside
    // this one. This hook names itself the session's newest; an older one
    // reads the new name on its next wake and ends. With no prompt between
    // them both hooks have the same `since`, so the newer sees every move
    // the older would have, and a move the older deferred is taken above.
    // Across the host: every waiting hook holds an inotify instance, and
    // the kernel's limit on them is per user. Checked before the claim, so
    // a hook that does not arm leaves an older waiter for the session in
    // place.
    let room = match deps.inotify_free() {
        Some(free) if free > INOTIFY_RESERVE => None,
        Some(_) => Some(INOTIFY_LOW),
        None => Some(INOTIFY_UNKNOWN),
    };
    if let Some(detail) = room {
        return line(
            deps,
            start,
            Outcome::WatchLost,
            None,
            None,
            None,
            Some(detail),
        );
    }
    let me = [i64::from(std::process::id()), start];
    if deps.guard().claim_waiter(&session, me).is_err() {
        return end(deps, start, Outcome::GuardFailed);
    }
    let superseded = |deps: &mut D| {
        deps.guard()
            .waiter(&session)
            .map(|w| w.is_some_and(|w| w != me))
    };
    if let Err(e) = deps.arm_move() {
        let kind = format!("{:?}", e.kind());
        return line(
            deps,
            start,
            Outcome::WatchLost,
            None,
            None,
            None,
            Some(&kind),
        );
    }
    let deadline = start.saturating_add(MAX_WAIT.as_secs() as i64);
    let gone = |deps: &mut D, now: i64| match superseded(deps) {
        Ok(true) => Some(line(
            deps,
            now,
            Outcome::MovedOn,
            None,
            None,
            None,
            Some(SUPERSEDED),
        )),
        Ok(false) => None,
        Err(_) => Some(line(
            deps,
            now,
            Outcome::GuardFailed,
            None,
            None,
            None,
            None,
        )),
    };
    // A hook that claimed the session between this one's claim and its
    // watch raised no event this hook can see.
    if let Some(outcome) = gone(deps, start) {
        return outcome;
    }

    // Read once after arming, so a move written before the watch is seen.
    let mut woke = Event::Swap;
    // A deferral taken above is answered on that first read or not at all.
    let mut pending_deferral = deferred.is_some();
    let (now, rec) = loop {
        let now = deps.now();
        match woke {
            Event::Swap => {
                if let Some(r) = deps.read_swap(now) {
                    let cycle = deps.read_cycle(now);
                    if qualifies(&r, cycle.as_ref(), since, last_resume, now) {
                        break (now, r);
                    }
                }
                if std::mem::take(&mut pending_deferral) {
                    line(
                        deps,
                        now,
                        Outcome::NotResumed,
                        None,
                        None,
                        None,
                        Some(DEFERRAL_DROPPED),
                    );
                }
            }
            Event::Prompted => match deps.guard().prompted_at(&session) {
                Ok(Some(t)) if t > start => return end(deps, now, Outcome::MovedOn),
                Ok(_) => {}
                Err(_) => return end(deps, now, Outcome::GuardFailed),
            },
            Event::Superseded => {
                if let Some(outcome) = gone(deps, now) {
                    return outcome;
                }
            }
            Event::SessionGone => return end(deps, now, Outcome::SessionGone),
            Event::WatchLost => return end(deps, now, Outcome::WatchLost),
            Event::Deadline => return end(deps, now, Outcome::NoCapacityTimeout),
        }
        woke = deps.wait_event(deadline);
    };

    let key = move_event_key(session_id, rec.seq, &rec.live_login, rec.swapped_at);
    event.set(Some(key.clone()));
    let r = Some(&rec);
    if !deps.auto_switch_on() {
        return line(deps, now, Outcome::Disabled, r, None, None, None);
    }
    match deps.guard().seen(&key) {
        Ok(false) => {}
        Ok(true) => return line(deps, now, Outcome::Duplicate, r, None, None, None),
        Err(_) => return line(deps, now, Outcome::GuardFailed, r, None, None, None),
    }
    let (pane, holder) = match deps.pane_check() {
        PaneCheck::Ready { pane, holder } => (pane, holder),
        PaneCheck::None => {
            return line(deps, now, Outcome::NotResumed, r, None, None, Some(NO_PANE));
        }
        PaneCheck::Unverified(reason) => {
            return line(
                deps,
                now,
                Outcome::PaneUnverified,
                r,
                None,
                None,
                Some(reason),
            );
        }
    };

    let now = deps.now();
    let redeferred = deferred == Some(rec.swapped_at);
    let (keys, detail) = match step(deps.move_screen(&pane), redeferred) {
        Step::Keys(k, d) => (k, d),
        Step::End(outcome, detail) => {
            return line(deps, now, outcome, r, Some(&pane), None, detail);
        }
        Step::Defer => {
            if deps.guard().defer_move(&session, rec.swapped_at).is_err() {
                return line(deps, now, Outcome::GuardFailed, r, Some(&pane), None, None);
            }
            return line(
                deps,
                now,
                Outcome::NotResumed,
                r,
                Some(&pane),
                None,
                Some(MOVE_DEFERRED),
            );
        }
    };
    let committed_at = match deps.guard().commit(&key, &session, start, now) {
        Ok(()) => now,
        Err(super::guard::CommitError::Duplicate) => {
            return line(deps, now, Outcome::Duplicate, r, Some(&pane), None, None);
        }
        Err(super::guard::CommitError::Io) => {
            return line(deps, now, Outcome::GuardFailed, r, Some(&pane), None, None);
        }
    };
    let mut delivered = 0u8;
    let mut failure: Option<String> = None;
    for &k in keys {
        if !deps.session_alive_now(holder) {
            failure = Some(super::SESSION_GONE.to_string());
            break;
        }
        if let Err(e) = deps.send_keys(&pane, k) {
            failure = Some(format!("{:?}", e.kind()));
            break;
        }
        delivered += 1;
    }
    if let Some(why) = failure {
        if deps.guard().release(&key, &session, committed_at).is_err() {
            let now = deps.now();
            line(deps, now, Outcome::GuardFailed, r, Some(&pane), None, None);
        }
        let now = deps.now();
        return line(
            deps,
            now,
            Outcome::ResumeKeysFailed,
            r,
            Some(&pane),
            Some(delivered),
            Some(&why),
        );
    }
    // One step per move: no event has been shown to mark when a later
    // capture may be taken, so the hook ends here. The resume keys end in
    // Enter, which lets the session go on and brings up the account-change
    // menu; no `Stop` or swap event follows while that menu is open, so it
    // waits for a person unless Claude Code honours the held
    // `approvedAccountMoves` pair. On this path only the first wait, at
    // `nothing was sent`, is removed.
    let now = deps.now();
    line(
        deps,
        now,
        Outcome::ResumedKeys,
        r,
        Some(&pane),
        Some(delivered),
        detail,
    )
}

/// Reads at most [`super::MAX_STDIN_BYTES`] of payload, decides, and
/// returns 0. Never writes stdout, never exits 2. When a log line could not
/// be written, one fixed line names the outcome and reason on stderr.
pub fn run_with_io<D: Deps + ?Sized>(
    stdin: impl Read,
    stderr: &mut dyn Write,
    deps: &mut D,
) -> i32 {
    let failed: LogFailed = Cell::new(None);
    let decided = catch_unwind(AssertUnwindSafe(|| {
        let raw = read_bounded(stdin, super::MAX_STDIN_BYTES).ok()?;
        if raw.len() as u64 > super::MAX_STDIN_BYTES {
            return None;
        }
        let input: HookInput = serde_json::from_slice(&raw).ok()?;
        Some(run_with(&input, deps, &failed))
    }));
    let late = match decided {
        Ok(None) => Some(Outcome::BadPayload),
        Err(_) => Some(Outcome::Panicked),
        Ok(Some(_)) => None,
    };
    if let Some(outcome) = late {
        let _ = catch_unwind(AssertUnwindSafe(|| {
            let now = deps.now();
            record(deps, now, &gate_line(None, outcome, String::new()), &failed);
        }));
    }
    if let Some((outcome, reason)) = failed.get() {
        let _ = writeln!(
            stderr,
            "amplihack move-resume: the resume.log line for outcome={} was not written \
             (reason={})",
            outcome.as_str(),
            reason.as_str()
        );
        let _ = stderr.flush();
    }
    0
}
