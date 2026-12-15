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
//! On a qualifying move it proves its pane ([`Deps::pane_check`]), reads
//! the screen ([`Deps::move_screen`]) and walks the screens a move brings
//! up, one step per screen:
//!
//! * `nothing was sent`: the resume keys.
//! * the account menu (#3852): one Down or Up at a time until the cursor
//!   is on `Continue, and don't ask again` when it is offered, else on
//!   `Copy to <account> and continue`, then Enter. `Exit Claude Code` and
//!   `Change login` are never chosen.
//! * the confirmation screen (#3850): Up from `Go Back`, then Enter on
//!   `Continue`. While its options are drawn dim (disabled), nothing.
//!
//! Each screen after the first is read after the pane has drawn again: the
//! hook watches the pane's output through tmux ([`Deps::watch_pane`],
//! [`super::pane_watch`]), and a draw ends its wait as [`Event::Redrawn`].
//! No timer, interval or retry is involved.
//!
//! A draw can be read before the hook's last key took effect, or while
//! Claude Code is partway through drawing a screen. So each step sends one
//! key (the resume keys go as one unit), and the next screen is checked
//! against what that key should make it show ([`Expect`]): a capture that
//! still shows the state before the key, or a frame the hook does not
//! recognise, waits for the next draw and adds no key. Exactly one step's
//! keys are on their way at any time, so the menu's cursor cannot be moved
//! past the target whether or not the menu wraps, and Enter goes only to a
//! cursor a capture showed on the target after every earlier key landed.
//! After the menu's Enter only the confirmation screen goes on; nothing
//! but Enter on `Continue` ends the walk as `resumed-keys`. A cursor that
//! shows where the hook's keys did not put it ends the walk with no keys
//! (`selection-unproven`). The waits of one walk read at most [`MAX_DRAWS`]
//! draws, after which the screen is left for a person (`selection-unproven`
//! or `confirm-unproven`), and at most [`MAX_STEPS`] key steps are taken.
//!
//! When the pane cannot be watched, the hook takes only the steps it took
//! alone before the walk (the resume keys, and Enter on the menu's target)
//! and ends: `resumed-keys` after the resume keys, and
//! `screen-unrecognised` with `confirm-unproven` after the menu's Enter,
//! whose confirmation screen cannot be read. After the resume keys, a
//! screen that is none of the move screens waits for the next draw, since
//! the menu can come up after the submitted prompt is drawn; a session
//! that goes on spends [`MAX_DRAWS`] and the walk ends `resumed-keys`.
//!
//! Each step that waits for a draw logs `keys-sent` with the keys sent so
//! far, so a walk still waiting shows in `resume.log`.
//!
//! A qualifying move whose capture shows none of the move screens, which
//! is what a session idle at its prompt shows, is deferred for the
//! session ([`defer_move`](super::guard::GuardStore::defer_move)) and
//! logged `not-resumed` with [`MOVE_DEFERRED`]. The hook then goes on
//! waiting. It watches the pane from the deferral and again from the
//! session's next prompt, since the menu can show before or after that
//! prompt's marker is written (an order read from the bundled script, not
//! observed), and walks the first move screen that shows, so a menu that
//! comes up for that prompt with no turn ending is answered (maintainer
//! comment on #3850), and it takes the deferral. Each time the watch
//! starts it reads the pane once, for a screen drawn before the watch was
//! on. A menu whose cursor is not yet proved does not end the watch: it
//! reads on, within the same budget, for a frame with the cursor proved.
//! Before the prompt it counts draws that show the session at its input
//! prompt against their own budget of [`MAX_PROMPT_DRAWS`], so typing
//! cannot spend the other budget, and counts any other draw, to at most
//! [`MAX_DRAWS`]; once either is spent it reads no draw until the
//! prompt. From the prompt it reads at most
//! [`MAX_DRAWS`] more, and ends (`moved-on`, [`DRAWS_SPENT`]) when none after the prompt shows a
//! move screen, as a turn that runs draws all the time; a second prompt
//! also ends it (`moved-on`). A newer rotator move while it waits replaces
//! the deferred one when it qualifies from the deferral's time. If it cannot watch the pane, or ends
//! first, the session's next hook takes the deferral and counts the
//! move as inside its turn, so a move made while the session was idle is
//! answered when the next prompt is refused, however many rotator cycles
//! have run since: the record, not the ledger's last cycle, says the
//! rotator made the move.
//!
//! When a move screen shows in that watch, which can be up to `MAX_WAIT`
//! after the move, the hook takes the deferral (ending `moved-on` with
//! [`SUPERSEDED`] when a newer hook took it first) and checks again,
//! before any key, that auto-switch is on (else `disabled`) and that the
//! swap record is still the same move and still [`qualifies`] (else
//! `not-resumed` with [`DEFERRAL_DROPPED`]): a hand switch, or a move onto
//! an API-key login, made while it watched gets no keys.
//!
//! A hook that took the deferral it walks, or whose commit claimed the
//! move, owns the walk: a newer waiter for the session (the refused turn's
//! own `Stop` names one just as the menu shows) does not end it, since the
//! newer hook cannot take the move and the menu would be left half-walked.
//! The newer hook goes on waiting for its own turn.
//!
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
//! ([`move_event_key`]) before the first keys and releases it when the
//! first step's keys fail. It writes no limit, ledger, no-room or model record, and it
//! always exits 0: it never wakes the session with exit 2. Nothing from the
//! pane, the payload or a login file is logged.

use super::decide::{move_event_key, session_id_ok, session_key};
use super::keys::SCREEN_UNKNOWN;
use super::keys::{Key, Pane, PaneCheck, RESUME_KEYS};
use super::log::LogEntry;
use super::move_screen::{
    AT_PROMPT, CONFIRM_UNPROVEN, Choice, MoveScreen, SELECTION_UNPROVEN, TURN_RUNNING,
};
use super::{Deps, Event, LOG_KEY_CHARS, LogFailed, NO_PANE, Outcome, gate_line, record};
use amplihack_types::HookInput;
use amplihack_utils::rotator_status::swap_record::SwapRecord;
use amplihack_utils::rotator_status::{CycleStatus, MAX_WAIT};
use amplihack_utils::secure_files::read_bounded;
use std::cell::Cell;
use std::io::{Read, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};

/// `detail` for keys sent to the account-change menu.
pub const MENU_ANSWERED: &str = "menu-answered";
/// `detail` for Down or Up keys that moved the account menu's cursor
/// toward its target, when the walk ended before Enter.
pub const MENU_MOVED: &str = "menu-moved";
/// `detail` for Enter on `Continue` in the confirmation screen (#3850).
pub const CONFIRM_ANSWERED: &str = "confirm-answered";
/// `detail` for Up from `Go Back` to `Continue` in the confirmation
/// screen, when the walk ended before Enter.
pub const CONFIRM_MOVED: &str = "confirm-moved";
/// `detail` of `guard-failed` for a copy confirmed in a pane that the
/// hook's environment does not name, so no link ties the session's records
/// to the new conversation id (issue #3852). The keys were still sent.
pub const COPY_UNLINKED: &str = "copy-unlinked";
/// The resume keys' step, which logs no `detail`.
const RESUMED: &str = "";
/// Most key steps one move takes: the resume keys, at most three single
/// moves on the menu and its Enter, the confirmation's Up and Enter, with
/// one to spare. It bounds a walk whose screens keep changing.
pub const MAX_STEPS: usize = 8;
/// Most counted pane draws one hook reads while it waits on a screen:
/// across a whole walk, and for the watch a deferred move starts, once from
/// the deferral and once from the session's next prompt. Each draw read is
/// one `tmux capture-pane` run. A walk needs a handful (one per key step,
/// and a few more for frames caught part-drawn or keys still on their
/// way); a pane whose draws go on without the expected screen, such as a
/// turn that runs, is left after this many.
///
/// Every draw counts here except one kind: before the next prompt's
/// marker, a deferred move's watch counts a capture that positively shows
/// the session idle at its input prompt ([`super::move_screen::AT_PROMPT`])
/// against [`MAX_PROMPT_DRAWS`] instead. Any capture that is not positively
/// that screen, a running turn among them, counts here. So a walk reads at
/// most this many captures, and a deferred watch at most twice this many
/// plus [`MAX_PROMPT_DRAWS`], with one more read each time its watch
/// starts.
pub const MAX_DRAWS: usize = 32;
/// Most draws of the idle input screen ([`super::move_screen::AT_PROMPT`])
/// a deferred move's watch reads before the next prompt's marker. Those
/// draws come from the person typing, one or two per keystroke, so this is
/// set above any typed prompt; an idle screen that redraws by itself (a
/// status line on an interval, say) also stops being read once it is
/// spent. After it, draws are not read until the marker.
pub const MAX_PROMPT_DRAWS: usize = 1024;
/// `detail` of `moved-on` for a deferred move's watch that read
/// [`MAX_DRAWS`] draws after the session's next prompt and saw no move
/// screen: the session went on, and its next hook takes the deferral.
pub const DRAWS_SPENT: &str = "draws-spent";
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
/// move the rotator's cycle recorded as one the hook acts on
/// (`SwapRecord::rotator_move_between_logins`, the one rule for both
/// kinds). A move between plan logins, a move onto the credit fallback
/// for want of plan room (issue #3867) among them, also needs the ledger
/// not to show the live login on overflow; issue #3851's move to or from a
/// credit login lands on one. Neither is written by a hand `profile switch`
/// or for an API-key login on either side. The ledger must still show the
/// record's login live and not as an API-key login, and the move must be
/// made at or after `since` (the session's last prompt, the hook's start,
/// or a deferred move's time), after the session's last resume, and not in
/// the future.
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
    r.rotator_move_between_logins()
        && (r.rotator_credit_move || !c.on_overflow())
        && r.from_login != r.live_login
        && c.live.as_deref() == Some(r.live_login.as_str())
        && !c.platform_live
        && r.swapped_at >= since
        && last_resume.is_none_or(|t| r.swapped_at > t)
        && r.swapped_at <= now
}

/// What the screen after the hook's last keys should show, so a capture
/// taken before those keys took effect is told apart from one taken after.
/// Each key step sends one key, or the resume keys as one unit, so at most
/// one step's keys are ever on their way when a screen is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Expect {
    /// No keys sent yet: the screen is the one the move brought up.
    First,
    /// The resume keys were sent.
    Resumed,
    /// One Down or Up was sent to the menu with its cursor on line `from`;
    /// the menu should next show it on line `to`.
    Cursor { from: usize, to: usize },
    /// Enter was sent to the menu's target: only the confirmation screen
    /// comes next.
    Confirmation,
    /// Up was sent from `Go Back`: the cursor should next be on
    /// `Continue`.
    OnContinue,
}

/// What the hook does at one screen of the walk.
#[derive(Debug, PartialEq, Eq)]
enum Step {
    /// Send this one key, or the resume keys, and expect the next screen
    /// to show `Expect`; the `detail` names the step. With `None`, no later
    /// screen is read.
    Keys(Vec<Key>, &'static str, Option<Expect>),
    /// Send nothing and read the pane again after its next draw.
    Wait,
    /// Send nothing and end with this outcome and `detail`.
    End(Outcome, &'static str),
}

/// The one step for a menu or confirmation screen read with no keys on
/// their way: Enter with the cursor on the target, else one Down or Up
/// toward it; Enter on `Continue`, else one Up from `Go Back`.
fn fresh(screen: MoveScreen) -> Option<Step> {
    match screen {
        MoveScreen::Menu { cursor, target, .. } if cursor == target => Some(Step::Keys(
            vec![Key::Enter],
            MENU_ANSWERED,
            Some(Expect::Confirmation),
        )),
        MoveScreen::Menu { cursor, target, .. } => {
            let (key, to) = if target > cursor {
                (Key::Down, cursor + 1)
            } else {
                (Key::Up, cursor - 1)
            };
            Some(Step::Keys(
                vec![key],
                MENU_MOVED,
                Some(Expect::Cursor { from: cursor, to }),
            ))
        }
        MoveScreen::Confirm {
            on_continue: true, ..
        } => Some(Step::Keys(vec![Key::Enter], CONFIRM_ANSWERED, None)),
        MoveScreen::Confirm {
            on_continue: false, ..
        } => Some(Step::Keys(
            vec![Key::Up],
            CONFIRM_MOVED,
            Some(Expect::OnContinue),
        )),
        _ => None,
    }
}

/// The step for `screen`, read after the keys that set `expect`.
///
/// Keys go out one at a time, and a screen leads to more keys only when it
/// shows what every key already sent should have made it show. A capture
/// that shows an earlier state (the last key is still on its way) or a
/// part-drawn frame waits for the next draw, so keys never pile up on a
/// stale screen and the cursor cannot overshoot the target, whether or not
/// the menu wraps.
///
/// * First screen: `nothing was sent` gets the resume keys; a menu or the
///   confirmation screen gets [`fresh`]'s step; a menu with no proved
///   cursor, or any other screen, gets no keys. A confirmation still drawn
///   dim waits.
/// * After the resume keys: the refusal still on screen is the pane drawing
///   the keys (wait); a menu or confirmation that comes up gets [`fresh`]'s
///   step; any other screen, such as the submitted prompt or an empty
///   capture drawn before the menu, waits too. The session going on is
///   told by [`MAX_DRAWS`] running out, which ends the walk as
///   `resumed-keys`.
/// * After one Down or Up: the menu with its cursor where that key puts it
///   gets the next step; still where it was, wait; anywhere else, no keys
///   (`selection-unproven`), as something other than the hook moved it. A
///   part-drawn or unreadable frame waits.
/// * After Enter on the menu: only the confirmation screen goes on, and it
///   gets [`fresh`]'s step. The menu still on screen (the Enter is on its
///   way), a dim confirmation, or any other frame waits: nothing but Enter
///   on `Continue` ends the walk as resumed.
/// * After Up on the confirmation: Enter once the cursor shows on
///   `Continue`; still on `Go Back` or not yet drawn, wait.
///
/// Every wait is bounded by [`MAX_DRAWS`] in the caller.
fn step(screen: MoveScreen, expect: Expect) -> Step {
    use MoveScreen as S;
    let unknown = |r| Step::End(Outcome::ScreenUnrecognised, r);
    match (expect, screen) {
        (Expect::First, S::NothingSent) => {
            Step::Keys(RESUME_KEYS.to_vec(), RESUMED, Some(Expect::Resumed))
        }
        (Expect::First, S::MenuSelectionUnproven) => unknown(SELECTION_UNPROVEN),
        (Expect::First, S::ConfirmUnproven) => Step::Wait,
        (Expect::First, S::Unrecognised(r)) => unknown(r),
        (Expect::First, s) => fresh(s).unwrap_or(Step::Wait),

        (Expect::Resumed, s) => fresh(s).unwrap_or(Step::Wait),

        (Expect::Cursor { to, .. }, s @ S::Menu { cursor, .. }) if cursor == to => {
            fresh(s).unwrap_or(Step::Wait)
        }
        (Expect::Cursor { from, .. }, S::Menu { cursor, .. }) if cursor == from => Step::Wait,
        (Expect::Cursor { .. }, S::Menu { .. } | S::Confirm { .. } | S::ConfirmUnproven) => {
            unknown(SELECTION_UNPROVEN)
        }
        (Expect::Cursor { .. }, _) => Step::Wait,

        (Expect::Confirmation, s @ S::Confirm { .. }) => fresh(s).unwrap_or(Step::Wait),
        (Expect::Confirmation, _) => Step::Wait,

        (
            Expect::OnContinue,
            s @ S::Confirm {
                on_continue: true, ..
            },
        ) => fresh(s).unwrap_or(Step::Wait),
        (Expect::OnContinue, S::Menu { .. } | S::MenuSelectionUnproven | S::NothingSent) => {
            unknown(CONFIRM_UNPROVEN)
        }
        (Expect::OnContinue, _) => Step::Wait,
    }
}

/// Whether `screen` ends a deferred move's watch: one of the screens a
/// move brings up, except a menu whose cursor is not yet proved. That is
/// most often the draw that brought the menu up, caught part-drawn, so the
/// watch reads on, within its budget, for a frame with the cursor proved.
fn ends_watch(screen: MoveScreen) -> bool {
    !matches!(
        screen,
        MoveScreen::Unrecognised(_) | MoveScreen::MenuSelectionUnproven
    )
}

/// The `detail` for a walk that cannot go on, because the pane's draws
/// cannot be waited on or [`MAX_DRAWS`] ran out: the screen is left for a
/// person. Named by what the walk was waiting for, else by the screen.
fn unwatched(screen: MoveScreen, expect: Expect) -> &'static str {
    match expect {
        Expect::Confirmation | Expect::OnContinue => CONFIRM_UNPROVEN,
        Expect::Cursor { .. } => SELECTION_UNPROVEN,
        Expect::First | Expect::Resumed => match screen {
            MoveScreen::Confirm { .. } | MoveScreen::ConfirmUnproven => CONFIRM_UNPROVEN,
            _ => SELECTION_UNPROVEN,
        },
    }
}

/// Decides one `move-resume` invocation. The outcome is for the log and
/// tests; the exit code is always 0. A pane watch the run started is
/// stopped before it returns.
pub fn run_with<D: Deps + ?Sized>(input: &HookInput, deps: &mut D, failed: &LogFailed) -> Outcome {
    let outcome = decide(input, deps, failed);
    deps.unwatch_pane();
    outcome
}

fn decide<D: Deps + ?Sized>(input: &HookInput, deps: &mut D, failed: &LogFailed) -> Outcome {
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
    // Issue #3852: a session copied to a new conversation id in this pane
    // hands its records to this one before they are read.
    if let Some(link) = deps.copy_link(None) {
        let lineage = deps.lineage();
        if deps
            .guard()
            .follow_copy(&link, &session, &lineage, start)
            .is_err()
        {
            return end(deps, start, Outcome::GuardFailed);
        }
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
    // A name that has gone counts as superseded too: a copy to a new
    // conversation id moves the session's waiter name to that id
    // (#3852), and no waiter outlives the name's retention.
    let superseded = |deps: &mut D| {
        deps.guard()
            .waiter(&session)
            .map(|w| w.is_none_or(|w| w != me))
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
    let (now, mut rec) = loop {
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
            // No pane is watched before a move qualifies.
            Event::Redrawn => {}
        }
        woke = deps.wait_event(deadline);
    };

    let mut key = move_event_key(session_id, rec.seq, &rec.live_login, rec.swapped_at);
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

    let redeferred = deferred == Some(rec.swapped_at);
    // A hook answering a deferred move took the deferral, so no newer hook
    // can take the move: it owns the walk from its first screen, and every
    // hook owns it once its commit claimed the move. An owner does not
    // stand down to a newer waiter (the refused turn's own `Stop` names
    // one just as the menu shows); the newer hook goes on waiting for its
    // own turn, and a commit it makes for the same move is `Duplicate`.
    let mut owns_walk = redeferred;
    let mut watching = false;
    let mut screen = deps.move_screen(&pane);
    if let MoveScreen::Unrecognised(reason @ (SCREEN_UNKNOWN | TURN_RUNNING | AT_PROMPT)) = screen {
        let now = deps.now();
        if redeferred {
            return line(
                deps,
                now,
                Outcome::ScreenUnrecognised,
                r,
                Some(&pane),
                None,
                Some(reason),
            );
        }
        if deps.guard().defer_move(&session, rec.swapped_at).is_err() {
            return line(deps, now, Outcome::GuardFailed, r, Some(&pane), None, None);
        }
        line(
            deps,
            now,
            Outcome::NotResumed,
            r,
            Some(&pane),
            None,
            Some(MOVE_DEFERRED),
        );
        // The session is idle. The account menu may show for its next
        // prompt with no turn ending (maintainer comment on #3850), either
        // before or after that prompt's marker is written: the order was
        // read from Claude Code's bundled script and not observed. So the
        // pane's draws are read from the deferral and again from the first
        // prompt marker, until a move screen shows. Before the marker the
        // session sits at its input prompt, idle or with a prompt being
        // typed, for as long as the person takes, and every keystroke is a
        // draw: a capture that positively shows that screen ([`AT_PROMPT`]:
        // the input line under its rule, with a finished reply above and no
        // working line between) counts against [`MAX_PROMPT_DRAWS`], set
        // above any typed prompt, so the menu is read after a prompt of any
        // length. Every other capture before the marker counts against
        // [`MAX_DRAWS`]: a turn running with no prompt typed, whether or not
        // its working line shows `esc to interrupt` ([`TURN_RUNNING`] or
        // [`SCREEN_UNKNOWN`]), and an unreadable pane. Once either budget
        // is spent, later draws wake the hook but are not read until the
        // prompt. From the marker every draw counts, to at most
        // [`MAX_DRAWS`]. A second prompt ends the watch (the first was
        // taken, so no menu held the session). The deferral stays recorded
        // until a move screen shows, so the session's next hook still takes
        // it when this one cannot watch the pane or ends first.
        let deferred_at = rec.swapped_at;
        let mut first_prompt: Option<i64> = None;
        let mut draws = 0usize;
        // A watch refused at the deferral is logged with its reason
        // (`AlreadyExists` when the pane already has a pipe of its own),
        // and tried again at the prompt.
        watching = match deps.watch_pane(&pane) {
            Ok(()) => true,
            Err(e) => {
                let kind = format!("{:?}", e.kind());
                let now = deps.now();
                line(
                    deps,
                    now,
                    Outcome::NotResumed,
                    Some(&rec),
                    Some(&pane),
                    None,
                    Some(&kind),
                );
                false
            }
        };
        // A draw between the capture above and the watch is not reported,
        // so the pane is read once more now the watch is on.
        if watching {
            screen = deps.move_screen(&pane);
        }
        let mut prompt_draws = 0usize;
        while !ends_watch(screen) {
            match deps.wait_event(deadline) {
                Event::Prompted => match deps.guard().prompted_at(&session) {
                    Ok(Some(t)) if t > start => match first_prompt {
                        Some(f) if t > f => {
                            let now = deps.now();
                            return line(
                                deps,
                                now,
                                Outcome::MovedOn,
                                Some(&rec),
                                Some(&pane),
                                None,
                                None,
                            );
                        }
                        Some(_) => continue,
                        None => {
                            first_prompt = Some(t);
                            draws = 0;
                            if !watching {
                                if let Err(e) = deps.watch_pane(&pane) {
                                    let kind = format!("{:?}", e.kind());
                                    let now = deps.now();
                                    return line(
                                        deps,
                                        now,
                                        Outcome::MovedOn,
                                        Some(&rec),
                                        Some(&pane),
                                        None,
                                        Some(&kind),
                                    );
                                }
                                watching = true;
                            }
                            screen = deps.move_screen(&pane);
                        }
                    },
                    Ok(_) => continue,
                    Err(_) => {
                        let now = deps.now();
                        return end(deps, now, Outcome::GuardFailed);
                    }
                },
                Event::Redrawn if watching && first_prompt.is_none() => {
                    if draws >= MAX_DRAWS || prompt_draws >= MAX_PROMPT_DRAWS {
                        continue;
                    }
                    screen = deps.move_screen(&pane);
                    if screen == MoveScreen::Unrecognised(AT_PROMPT) {
                        prompt_draws += 1;
                    } else {
                        draws += 1;
                    }
                }
                Event::Redrawn if watching => {
                    draws = draws.saturating_add(1);
                    if draws > MAX_DRAWS {
                        let now = deps.now();
                        return line(
                            deps,
                            now,
                            Outcome::MovedOn,
                            Some(&rec),
                            Some(&pane),
                            None,
                            Some(DRAWS_SPENT),
                        );
                    }
                    screen = deps.move_screen(&pane);
                }
                Event::Redrawn => continue,
                // A newer rotator move while the hook waits: the menu that
                // shows answers the newest move, so a newer record that
                // qualifies from the deferral's time replaces the one
                // deferred. Any other record is left to the check before
                // the first key.
                Event::Swap => {
                    let now = deps.now();
                    let Some(newer) = deps.read_swap(now).filter(|n| n.seq != rec.seq) else {
                        continue;
                    };
                    let Ok(last_resume) = deps.guard().last_resume(&session) else {
                        return line(
                            deps,
                            now,
                            Outcome::GuardFailed,
                            Some(&rec),
                            Some(&pane),
                            None,
                            None,
                        );
                    };
                    let cycle = deps.read_cycle(now);
                    if qualifies(&newer, cycle.as_ref(), deferred_at, last_resume, now) {
                        key = move_event_key(
                            session_id,
                            newer.seq,
                            &newer.live_login,
                            newer.swapped_at,
                        );
                        event.set(Some(key.clone()));
                        rec = newer;
                    }
                    continue;
                }
                Event::Superseded => {
                    let now = deps.now();
                    match gone(deps, now) {
                        Some(outcome) => return outcome,
                        None => continue,
                    }
                }
                other => {
                    let outcome = match other {
                        Event::SessionGone => Outcome::SessionGone,
                        Event::Deadline => Outcome::NoCapacityTimeout,
                        _ => Outcome::WatchLost,
                    };
                    let now = deps.now();
                    return end(deps, now, outcome);
                }
            }
        }
        let r = Some(&rec);
        // The deferral is this hook's to answer only while it is still
        // recorded as this move: a newer hook that took it first is the one
        // that answers the move, and a newer deferral is left for it.
        let now = deps.now();
        match deps.guard().take_deferred_move(&session) {
            Ok(Some(t)) if t == deferred_at => {}
            Ok(taken) => {
                if let Some(t) = taken
                    && deps.guard().defer_move(&session, t).is_err()
                {
                    return line(deps, now, Outcome::GuardFailed, r, Some(&pane), None, None);
                }
                return line(
                    deps,
                    now,
                    Outcome::MovedOn,
                    r,
                    Some(&pane),
                    None,
                    Some(SUPERSEDED),
                );
            }
            Err(_) => {
                return line(deps, now, Outcome::GuardFailed, r, Some(&pane), None, None);
            }
        }
        // The watch can last up to `MAX_WAIT`, and the record and the
        // setting were read when it began. Before any key, both are read
        // again: auto-switch must still be on, and the swap record must
        // still be this move and still qualify, so a hand `profile switch`
        // or a move onto an API-key login since then gets no keys (#3851).
        if !deps.auto_switch_on() {
            return line(deps, now, Outcome::Disabled, r, Some(&pane), None, None);
        }
        let Ok(last_resume) = deps.guard().last_resume(&session) else {
            return line(deps, now, Outcome::GuardFailed, r, Some(&pane), None, None);
        };
        let current = deps.read_swap(now);
        let cycle = deps.read_cycle(now);
        let still = current.as_ref().is_some_and(|c| {
            c.seq == rec.seq
                && c.swapped_at == rec.swapped_at
                && c.live_login == rec.live_login
                && c.from_login == rec.from_login
                && qualifies(c, cycle.as_ref(), deferred_at, last_resume, now)
        });
        if !still {
            return line(
                deps,
                now,
                Outcome::NotResumed,
                r,
                Some(&pane),
                None,
                Some(DEFERRAL_DROPPED),
            );
        }
        owns_walk = true;
    }
    let r = Some(&rec);

    // The walk: one step per screen, each screen after the first read
    // after the pane has drawn again ([`Deps::watch_pane`]), until Enter on
    // the confirmation's `Continue` or a screen the hook does not answer.
    let mut delivered = 0u8;
    let mut committed_at: Option<i64> = None;
    let mut last_detail: Option<&'static str> = None;
    let mut steps = 0usize;
    let mut draws = 0usize;
    let mut expect = Expect::First;
    // Whether Enter went to the menu's copy option, so the session goes on
    // under a new conversation id once the confirmation is answered. The
    // confirmation screen's own form decides when it shows one.
    let mut copied = false;
    loop {
        let walked = committed_at.is_some();
        match step(screen, expect) {
            Step::End(outcome, detail) => {
                let now = deps.now();
                // `resumed-keys` here is the session going on after the
                // resume keys, which log no `detail`.
                let detail = if outcome == Outcome::ResumedKeys {
                    last_detail
                } else {
                    Some(detail)
                };
                let sent = walked.then_some(delivered);
                return line(deps, now, outcome, r, Some(&pane), sent, detail);
            }
            Step::Wait if !watching => {
                if deps.watch_pane(&pane).is_err() {
                    let now = deps.now();
                    let sent = walked.then_some(delivered);
                    let detail = Some(unwatched(screen, expect));
                    return line(
                        deps,
                        now,
                        Outcome::ScreenUnrecognised,
                        r,
                        Some(&pane),
                        sent,
                        detail,
                    );
                }
                watching = true;
                // A draw between the capture and the watch is not
                // reported, so the pane is read once more now.
                screen = deps.move_screen(&pane);
                continue;
            }
            Step::Wait => {}
            Step::Keys(keys, detail, next) => {
                steps += 1;
                // A step that leads to another screen needs the pane's next
                // draw. Without a watch, only the steps the hook took alone
                // before the walk (the resume keys, and Enter on the menu's
                // target) are sent, and the hook ends after them.
                let mut next = next;
                if next.is_some() && !watching {
                    if deps.watch_pane(&pane).is_ok() {
                        watching = true;
                    } else if keys.last() == Some(&Key::Enter) {
                        next = None;
                    } else {
                        let now = deps.now();
                        let sent = walked.then_some(delivered);
                        let detail = Some(unwatched(screen, expect));
                        return line(
                            deps,
                            now,
                            Outcome::ScreenUnrecognised,
                            r,
                            Some(&pane),
                            sent,
                            detail,
                        );
                    }
                }
                if steps > MAX_STEPS {
                    let now = deps.now();
                    let detail = Some(unwatched(screen, expect));
                    return line(
                        deps,
                        now,
                        Outcome::ScreenUnrecognised,
                        r,
                        Some(&pane),
                        Some(delivered),
                        detail,
                    );
                }
                if committed_at.is_none() {
                    let now = deps.now();
                    match deps.guard().commit(&key, &session, start, now) {
                        Ok(()) => committed_at = Some(now),
                        Err(super::guard::CommitError::Duplicate) => {
                            return line(deps, now, Outcome::Duplicate, r, Some(&pane), None, None);
                        }
                        Err(super::guard::CommitError::Io) => {
                            return line(
                                deps,
                                now,
                                Outcome::GuardFailed,
                                r,
                                Some(&pane),
                                None,
                                None,
                            );
                        }
                    }
                }
                let mut failure: Option<String> = None;
                for &k in &keys {
                    if !deps.session_alive_now(holder) {
                        failure = Some(super::SESSION_GONE.to_string());
                        break;
                    }
                    if let Err(e) = deps.send_keys(&pane, k) {
                        failure = Some(format!("{:?}", e.kind()));
                        break;
                    }
                    delivered = delivered.saturating_add(1);
                }
                if let Some(why) = failure {
                    // A failure in the first step frees the move for another
                    // hook, as before the walk: the resume keys start with
                    // Escape and C-u, which clear a partial earlier run.
                    if steps == 1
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
                last_detail = (detail != RESUMED).then_some(detail);
                match screen {
                    MoveScreen::Menu { choice, .. } if detail == MENU_ANSWERED => {
                        copied = choice == Choice::Copy;
                    }
                    MoveScreen::Confirm {
                        form: Some(form), ..
                    } => copied = form == Choice::Copy,
                    _ => {}
                }
                // Issue #3852: after a copy the session's next hook in this
                // pane carries a new id; the mark lets it take over the
                // records. It names the Claude Code process that holds the
                // pane, so only a hook of that same process takes them.
                if detail == CONFIRM_ANSWERED && copied {
                    let now = deps.now();
                    let me = deps
                        .lineage()
                        .into_iter()
                        .find(|p| p[0] == u64::from(holder));
                    let unmarked = match (deps.copy_link(Some(&pane)), me) {
                        (Some(link), Some(me)) => deps
                            .guard()
                            .mark_copy(&link, &session, me, now)
                            .err()
                            .map(|_| None),
                        _ => Some(Some(COPY_UNLINKED)),
                    };
                    if let Some(detail) = unmarked {
                        line(
                            deps,
                            now,
                            Outcome::GuardFailed,
                            r,
                            Some(&pane),
                            None,
                            detail,
                        );
                    }
                }
                match next {
                    Some(n) => {
                        expect = n;
                        let now = deps.now();
                        line(
                            deps,
                            now,
                            Outcome::KeysSent,
                            r,
                            Some(&pane),
                            Some(delivered),
                            (detail != RESUMED).then_some(detail),
                        );
                    }
                    None => {
                        let now = deps.now();
                        // Enter on `Continue` ends the walk as resumed. The
                        // resume keys sent with no watch are the hook's
                        // pre-walk step and end the same way. Enter on the
                        // menu with no watch brings up a confirmation
                        // screen that cannot be read: it is left for a
                        // person, and the log says so.
                        let (outcome, detail) = if detail == MENU_ANSWERED {
                            (Outcome::ScreenUnrecognised, Some(CONFIRM_UNPROVEN))
                        } else {
                            (Outcome::ResumedKeys, last_detail)
                        };
                        return line(deps, now, outcome, r, Some(&pane), Some(delivered), detail);
                    }
                }
            }
        }
        // Wait for the pane's next draw. A prompt or a new swap record
        // does not end the walk: the screen says where the session is. At
        // most [`MAX_DRAWS`] draws are read for one walk.
        draws += 1;
        if draws > MAX_DRAWS {
            let now = deps.now();
            let sent = committed_at.is_some().then_some(delivered);
            let (outcome, detail) = if expect == Expect::Resumed {
                (Outcome::ResumedKeys, last_detail)
            } else {
                (Outcome::ScreenUnrecognised, Some(unwatched(screen, expect)))
            };
            return line(deps, now, outcome, r, Some(&pane), sent, detail);
        }
        screen = loop {
            match deps.wait_event(deadline) {
                Event::Redrawn => break deps.move_screen(&pane),
                Event::Swap | Event::Prompted => continue,
                // Left half-walked, the menu would wait for a person: the
                // newer hook cannot take this move (see `owns_walk`).
                Event::Superseded if owns_walk || committed_at.is_some() => continue,
                Event::Superseded => {
                    let now = deps.now();
                    match gone(deps, now) {
                        Some(outcome) => return outcome,
                        None => continue,
                    }
                }
                other => {
                    let outcome = match other {
                        Event::SessionGone => Outcome::SessionGone,
                        Event::Deadline => Outcome::NoCapacityTimeout,
                        _ => Outcome::WatchLost,
                    };
                    let now = deps.now();
                    let sent = committed_at.is_some().then_some(delivered);
                    return line(deps, now, outcome, r, Some(&pane), sent, last_detail);
                }
            }
        };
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
