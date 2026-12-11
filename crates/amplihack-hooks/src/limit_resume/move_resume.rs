//! `amplihack-hooks move-resume` (issue #3777): a `Stop` hook, registered
//! with `asyncRewake: true` beside `limit-resume`, that goes on with a
//! Claude Code session a rotator login move stopped.
//!
//! Claude Code refuses to send a turn for a session another account
//! started. It prints `This session belongs to another account, so nothing
//! was sent.` and, when the session goes on, shows the account-change
//! menu. No `StopFailure` is raised for that turn; `Stop` is. The hook
//! acts only on the rotator's own move between plan logins inside this
//! session's turn ([`qualifies`]), never on a hand `profile switch`, an
//! overflow or API-key move, or a move from before the turn.
//!
//! Order: auto-switch on, a `Stop` payload with a usable session id, no
//! `stop_hook_active`, a rotator that runs. Then it arms the same watches as
//! `limit-resume` and reads the swap record once. A record that qualifies is
//! acted on at once; otherwise the hook waits, in [`Deps::wait_event`],
//! for the next record, a prompt in the session (it moved on), the
//! session's exit or `MAX_WAIT`. It never sleeps, retries or polls.
//!
//! On a qualifying move it proves its pane ([`Deps::pane_check`]) and takes
//! one capture ([`Deps::move_screen`]). Each step answers one proved screen:
//!
//! * `nothing was sent`: the resume keys, once.
//! * the account-change menu with `Continue, and don't ask again` the
//!   selected line: Enter.
//! * the confirm screen with `Continue` selected, directly after this
//!   hook's menu answer: Enter.
//!
//! Any other screen gets no keys and `screen-unrecognised` with a fixed
//! `detail`. Enter is never sent to a menu whose selected line is another
//! option, `Exit Claude Code` included. After keys, the next capture is
//! taken only when the session's `UserPromptSubmit` hook records a prompt,
//! which the typed `continue` raises; with no such event the hook takes no
//! further step.
//!
//! The path claims the move with [`GuardStore::commit`] under its own key
//! ([`decide::move_event_key`]) before the first key and releases it when
//! that first step's keys fail. It writes no limit, ledger, no-room or
//! model record, and it always exits 0: it never wakes the session with
//! exit 2. Nothing from the pane, the payload or a login file is logged.

use super::decide::{move_event_key, session_id_ok, session_key};
use super::keys::{Key, Pane, PaneCheck, RESUME_KEYS};
use super::log::LogEntry;
use super::move_screen::{CONFIRM_UNPROVEN, MOVE_UNPROVEN, MoveScreen, SELECTION_UNPROVEN};
use super::{Deps, Event, LOG_KEY_CHARS, LogFailed, NO_PANE, Outcome, gate_line, record};
use amplihack_types::HookInput;
use amplihack_utils::rotator_status::swap_record::SwapRecord;
use amplihack_utils::rotator_status::{CycleStatus, MAX_WAIT};
use amplihack_utils::secure_files::read_bounded;
use std::cell::Cell;
use std::io::{Read, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};

/// The ledger outcome of a rotator cycle's swap. A hand `profile switch`
/// records `switched`, which never qualifies.
const ROTATOR_SWAP: &str = "swapped";

/// `detail` for keys sent to the account-change menu.
pub const MENU_ANSWERED: &str = "account-change-menu";
/// `detail` for keys sent to the confirm screen after the menu.
pub const CONFIRM_ANSWERED: &str = "account-change-confirm";

/// Whether `r`, with the ledger's last cycle `cycle` read at the same
/// moment, is the rotator's own move between plan logins inside this
/// session's turn: a real move, a `swapped` cycle that left `r`'s login
/// live, no overflow and no API-key login on either side, made at or after
/// `since` (the session's last prompt, or the hook's start), after the
/// session's last resume, and not in the future.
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
    r.from_login != r.live_login
        && c.outcome.as_deref() == Some(ROTATOR_SWAP)
        && c.live.as_deref() == Some(r.live_login.as_str())
        && r.overflow.is_none()
        && c.overflow.is_none()
        && !c.platform_live
        && r.swapped_at >= since
        && last_resume.is_none_or(|t| r.swapped_at > t)
        && r.swapped_at <= now
}

/// What one step sends, and the `detail` its line carries.
enum Step {
    Keys(&'static [Key], Option<&'static str>, bool),
    End(Outcome, Option<&'static str>),
}

/// The step for `screen`, given what this hook has already sent.
fn step(screen: MoveScreen, sent: bool, menu_answered: bool) -> Step {
    const ENTER: &[Key] = &[Key::Enter];
    match screen {
        MoveScreen::NothingSent if !sent => Step::Keys(&RESUME_KEYS, None, false),
        MoveScreen::MenuDontAskSelected if !menu_answered => {
            Step::Keys(ENTER, Some(MENU_ANSWERED), true)
        }
        MoveScreen::ConfirmContinueSelected if menu_answered => {
            Step::Keys(ENTER, Some(CONFIRM_ANSWERED), false)
        }
        MoveScreen::MenuSelectionUnproven => {
            Step::End(Outcome::ScreenUnrecognised, Some(SELECTION_UNPROVEN))
        }
        MoveScreen::ConfirmContinueSelected | MoveScreen::ConfirmUnproven => {
            Step::End(Outcome::ScreenUnrecognised, Some(CONFIRM_UNPROVEN))
        }
        MoveScreen::NothingSent | MoveScreen::MenuDontAskSelected => {
            Step::End(Outcome::ScreenUnrecognised, Some(MOVE_UNPROVEN))
        }
        // After keys, a screen none of these is the session going on.
        MoveScreen::Unrecognised(_) if sent => Step::End(Outcome::MovedOn, None),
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
    if deps.rotator_down(start) {
        return end(deps, start, Outcome::RotatorDown);
    }
    if deps.guard().prepare(start).is_err() {
        return end(deps, start, Outcome::GuardFailed);
    }
    let (Ok(last_resume), Ok(prompted)) = (
        deps.guard().last_resume(&session),
        deps.guard().prompted_at(&session),
    ) else {
        return end(deps, start, Outcome::GuardFailed);
    };
    // The turn began at the session's last prompt; without a marker only a
    // move made after this hook started is known to fall after it.
    let since = prompted.filter(|&t| t <= start).unwrap_or(start);
    if let Err(e) = deps.arm() {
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

    // Read once after arming, so a move written before the watch is seen.
    let mut woke = Event::Swap;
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
            }
            Event::Prompted => match deps.guard().prompted_at(&session) {
                Ok(Some(t)) if t > start => return end(deps, now, Outcome::MovedOn),
                Ok(_) => {}
                Err(_) => return end(deps, now, Outcome::GuardFailed),
            },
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

    let mut committed_at: Option<i64> = None;
    let mut sent = false;
    let mut menu_answered = false;
    loop {
        let now = deps.now();
        let screen = deps.move_screen(&pane);
        let (keys, detail, is_menu) = match step(screen, sent, menu_answered) {
            Step::Keys(k, d, m) => (k, d, m),
            Step::End(outcome, detail) => {
                return line(deps, now, outcome, r, Some(&pane), None, detail);
            }
        };
        if committed_at.is_none() {
            match deps.guard().commit(&key, &session, start, now) {
                Ok(()) => committed_at = Some(now),
                Err(super::guard::CommitError::Duplicate) => {
                    return line(deps, now, Outcome::Duplicate, r, Some(&pane), None, None);
                }
                Err(super::guard::CommitError::Io) => {
                    return line(deps, now, Outcome::GuardFailed, r, Some(&pane), None, None);
                }
            }
        }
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
            // Only a first step that did not arrive is no resume at all.
            if !sent
                && let Some(at) = committed_at
                && deps.guard().release(&key, &session, at).is_err()
            {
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
        sent = true;
        menu_answered |= is_menu;
        let now = deps.now();
        line(
            deps,
            now,
            Outcome::ResumedKeys,
            r,
            Some(&pane),
            Some(delivered),
            detail,
        );
        if detail == Some(CONFIRM_ANSWERED) {
            return Outcome::ResumedKeys;
        }
        // The next capture is taken only on a prompt event: the typed
        // `continue` raises the session's `UserPromptSubmit` hook.
        loop {
            match deps.wait_event(deadline) {
                Event::Prompted => break,
                Event::Swap => {}
                Event::SessionGone => {
                    let now = deps.now();
                    return end(deps, now, Outcome::SessionGone);
                }
                Event::WatchLost | Event::Deadline => return Outcome::ResumedKeys,
            }
        }
    }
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
