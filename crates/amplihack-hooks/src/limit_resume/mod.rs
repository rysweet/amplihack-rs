//! `amplihack-hooks limit-resume` (issues #1658, #2085): a `StopFailure`
//! hook, registered with matcher `rate_limit` and `asyncRewake: true`, that
//! resumes a Claude Code session stopped by a usage limit once the login
//! rotator (`amplihack profile rotate`) has swapped to a login with room.
//!
//! Order of checks (see [`decide::gate`]): auto-switch on, a limit stop
//! with a usable session id, no `stop_hook_active`, an event not resumed
//! before, a rotator that runs (see
//! [`rotator_status::rotator_down`]). Directly after the
//! `stop_hook_active` check, a session that is not interactive
//! ([`Deps::session_interactive`], issue #3791) ends at once with
//! `watch-lost` and [`move_resume::NOT_INTERACTIVE`], before the duplicate
//! check, unless it is the print-mode session of issue #3977 (below). Then the hook takes a snapshot of the
//! swap record (`rotate/swap.json`), arms its watches ([`Deps::arm`]),
//! hands a stop on the live login of a `~/.claude` session to the rotator
//! ([`Deps::note_limit`], issue #3392), reads the record once, and blocks in [`Deps::wait_event`] until the
//! rotator writes a new record, the user prompts in the session (see
//! [`record_prompt`], called by the `UserPromptSubmit` hook), the session
//! exits, a watch is lost or `MAX_WAIT` passes. It never polls and never
//! sleeps. A record resumes only when
//! [`judge_model_at`] says so: different from the snapshot, swapped after
//! the stop, onto a login below 100% on both windows. Issue #3706: a stop
//! that names one model's limit ([`decide::stop_model`]) resumes only onto a
//! login the record does not list as without room for that model; a stop
//! that names none is judged as before ([`swap_record::judge_at`]).
//!
//! The hand-off to the rotator takes place at three points, under one rule:
//! a limit stop whose time the transcript gives, on the login the ledger
//! named live at the start and not on one a swap had already left, in a
//! session on `~/.claude`. A session that waits hands the stop on after its
//! watches are armed and before the first read. Issue #3977: a print-mode
//! session whose stop that rule hands on, and whose Claude process no step
//! supervisor started, waits as an interactive session does and is woken by
//! exit 2 alone, since it has no screen; a print-mode run that ends before
//! its wait still hands the stop on. Issue #3896: any other print-mode
//! session ends with `not-interactive`, and hands the stop on first unless its
//! Claude process is the one a step supervisor's attempt started
//! ([`Deps::session_supervised`]; a `claude` started from inside that step
//! is not), and a delivery the guard reads as a duplicate hands it on
//! before it ends as `duplicate`, since the first delivery may have been
//! handled by a release that handed nothing on. The outgoing-login part of
//! the rule reads no
//! guard state when the stop time is known, so the print-mode hand-off,
//! which runs before any guard failure is acted on, applies it in full. A
//! supervised step's launcher records the step's
//! limit itself, by rules the hook cannot apply because it does not know
//! the step's model: a spend limit that names no model, met by a step on
//! one model on a plan login, is recorded as a limit on that model with no
//! block (#3817), and a spend limit that states a window writes a block of
//! that window's kind (#3702). `note-limit` keeps a record or block that
//! already stands as it is, so a repeat adds no record and no block. For a
//! limit that is not on one model, `note-limit` logs one rotate-log line
//! saying the block stands, as it does for any stop handed on while one
//! stands. The hand-off changes no resume decision.
//!
//! On a resume the hook re-checks the toggle and moved-on, takes a verdict
//! on its tmux pane ([`keys::PaneCheck`]) and, for a proved pane, on what
//! that pane is showing ([`keys::ScreenCheck`]), and then takes exactly one
//! path (D7). With a pane proved to be its own terminal, showing a screen
//! the keys answer, it records the resume with
//! [`guard::GuardStore::commit`] under the lock, sends Escape, C-u,
//! `continue` and Enter ([`keys::RESUME_KEYS`]) and exits 0
//! (`resumed-keys`). Otherwise it records nothing and exits 2 with
//! `RESUME_MSG` and a newline on stderr. A key that fails stops the rest
//! (`resume-keys-failed`), releases the commit with
//! [`guard::GuardStore::release`] so the event stays armed, and never falls
//! back to exit 2. Stdout is never written.
//!
//! Only a resume that reached the session is recorded (issue #3104). The
//! exit-2 wake cannot answer Claude Code's usage-limit menu, which holds
//! the session's input, so it records nothing and the next room event tries
//! again. The three outcomes that take it are told apart in the log instead
//! of falling through silently (issue #2695): `not-resumed` when no pane
//! was named or found, `pane-unverified` when a pane was named or found but
//! not proved to be the session's own terminal (with the reason in
//! `detail`), and `screen-unrecognised` when the terminal is the session's
//! but it was not showing a screen the keys answer. The last also writes
//! [`UNRECOGNISED_MSG`] before `RESUME_MSG`, so a refusal to type is not
//! left to the log alone. Before a wake the hook reads the guard once more,
//! without the lock, and ends as `duplicate` if another hook has resumed
//! the session with keys since this one started, so it never wakes a
//! session into a running turn.
//!
//! The hook reads only the toggle, the profile-root pointer, the rotate
//! ledger, swap record and pid file, the rotator's `/proc/<pid>/cmdline`,
//! `/proc/<pid>/{stat,fd/0}` of its own ancestry, `/proc/<pid>/{comm,cmdline}`
//! of its ancestry up to the session's Claude process (matched and
//! dropped), its own `$CLAUDE_CODE_ENTRYPOINT`,
//! `$AMPLIHACK_STEP_SUPERVISED`, `$TMUX`, `$TMUX_PANE`,
//! the tmux pane ids and ttys of its server when the environment names no
//! pane, and the visible text of its own pane (all matched and dropped;
//! never logged), and its own resume state; it never opens a login file. Of
//! the transcript it reads only the last timed entry's `timestamp`, through
//! [`swap_record::read_stop_time`] in `amplihack-utils`, to learn when the
//! session stopped; nothing from it is logged, hashed or echoed. Besides
//! `tmux` it starts one program, `amplihack profile note-limit`, from
//! `crate::limit_note`, with the stop text on its standard input only.

pub mod decide;
pub mod guard;
mod inotify_room;
pub mod keys;
pub mod log;
pub mod move_resume;
pub mod move_screen;
pub mod pane_watch;
pub mod print_mode;

use amplihack_types::HookInput;
use amplihack_utils::file_event::{PROMPT_MASK, SWAP_MASK, Waiter, Watch, Woke};
use amplihack_utils::organisation_affinity::Affinity;
use amplihack_utils::rotator_status::swap_record::{
    self, Judgement, SWAP_FILE, SwapRecord, judge_model_at, rotate_dir, stopped_on_outgoing,
};
use amplihack_utils::rotator_status::{self, CycleStatus, MAX_WAIT, note_limit};
use amplihack_utils::secure_files::{euid, read_bounded};
use decide::{Facts, Gate, event_key, gate, is_limit, session_id_ok, session_key};
use guard::{CommitError, FsGuard, GuardStore};
use keys::{Key, Pane, PaneCheck, PromptScreen, RESUME_KEYS, ScreenCheck};
use log::{LogEntry, LogWriteFailure, reduce_error};
use std::cell::Cell;
use std::io::{self, Read, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// What the woken model is told on the exit-2 path. Fixed text: nothing
/// from the payload is echoed into the model's context.
pub const RESUME_MSG: &str = "amplihack: the login rotator reports a login with capacity. \
     Continue the task you were working on; if the usage limit is still in place, stop and wait.";

/// What the woken model is told before [`RESUME_MSG`] when the hook proved
/// the pane but did not recognise what it was showing, so it typed nothing.
/// Fixed text: no part of the capture is echoed into the model's context.
pub const UNRECOGNISED_MSG: &str = "amplihack: limit-resume proved this session's terminal but did not recognise what it was \
     showing, so it typed nothing into it. If a usage-limit prompt is still there, press Esc \
     and continue the session by hand.";

/// Larger hook payloads are ignored.
pub const MAX_STDIN_BYTES: u64 = 1024 * 1024;

/// Hash prefix length used in the log.
const LOG_KEY_CHARS: usize = 12;

/// The `detail` logged when the session exits while keys are sent.
const SESSION_GONE: &str = "session-gone";

/// The `detail` logged with `not-resumed` when no tmux pane was named by
/// the session's environment or found on its terminal, so there was
/// nothing to send keys to. A fixed word, like the refusal reasons in
/// [`keys::UNVERIFIED_REASONS`] but distinct from them: no environment
/// value, pane id, tty or `/proc` text is ever logged.
const NO_PANE: &str = "no-tmux-pane";

/// The `detail` logged with `moved-on` at a prompt event when the proved
/// pane was read and shows none of [`keys::SCREEN_MARKERS`]: the session has
/// left the limit screen (#3771).
pub const LIMIT_SCREEN_GONE: &str = "limit-screen-gone";

/// The `detail` logged with `moved-on` at the re-check before a resume when
/// the proved pane was read and shows no stop line
/// ([`keys::STOPPED_MARKER`], the spend-limit line,
/// [`keys::is_spend_limit_line`], #3784, or a per-model stop line,
/// [`keys::is_model_limit_line`]) and no [`keys::MENU_MARKER`]
/// below the last conversation turn on screen (#3771). A stop line still in
/// view above a person's turn is not the line holding the pane, so it ends
/// the wait with this detail too.
pub const STOP_LINE_ABSENT: &str = "stop-line-absent";

/// The `detail` logged with `limit-note-failed` when the `amplihack`
/// binary could not be found or started (issue #3392).
pub const NOTE_NOT_STARTED: &str = "note-not-started";

/// Every `detail` a `limit-note-failed` line can carry. The hook does not
/// wait for `amplihack profile note-limit`, so it knows only whether the
/// command started; the command logs its own outcome in the rotate log.
/// Fixed words: the stop text and the error are never logged.
pub const LIMIT_NOTE_FAILURES: [&str; 1] = [NOTE_NOT_STARTED];

/// The `detail` logged with `watch-lost` when a print-mode limit stop in a
/// session on `~/.claude` is not handed on because no stop time was read
/// from its transcript (issue #3994).
pub const NO_STOP_TIME: &str = "no-stop-time";

/// As [`NO_STOP_TIME`], when the ledger names no live login.
pub const LIVE_LOGIN_UNKNOWN: &str = "live-login-unknown";

/// As [`NO_STOP_TIME`], when the session stopped on the login the rotator
/// has since moved away from (#2235).
pub const OUTGOING_LOGIN: &str = "outgoing-login";

/// Every `detail` that says why a print-mode limit stop in a session on
/// `~/.claude` was not handed to the rotator (issue #3994), in the order
/// the hand-off rule checks them. Fixed words: no transcript, ledger or
/// login text is logged.
pub const NOT_HANDED_ON: [&str; 3] = [NO_STOP_TIME, LIVE_LOGIN_UNKNOWN, OUTGOING_LOGIN];

/// Every `detail` a `moved-on` line can carry (#3771): the two screen
/// verdicts above, [`keys::SCREEN_UNREADABLE`], `no-tmux-pane` for no pane
/// to read, and any of [`keys::UNVERIFIED_REASONS`] for a pane that was not
/// proved. Fixed words, so no screen or environment text is logged.
pub const MOVED_ON_REASONS: [&str; 4] = [
    LIMIT_SCREEN_GONE,
    STOP_LINE_ABSENT,
    keys::SCREEN_UNREADABLE,
    NO_PANE,
];

/// How one invocation ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// A new swap record with room was seen and the session given the
    /// exit-2 wake, but no tmux pane was named or found (`detail` is
    /// `no-tmux-pane`). Nothing was typed and nothing was recorded, so the
    /// event stays armed and the next room event tries again. A session
    /// held on the usage-limit menu stays there until then.
    NotResumed,
    /// As `NotResumed`, for a pane, named or found, that the hook could not
    /// prove is the session's own terminal. `detail` carries one of
    /// [`keys::UNVERIFIED_REASONS`].
    PaneUnverified,
    /// As `NotResumed`, for a session whose pane was proved but whose
    /// screen held none of [`keys::SCREEN_MARKERS`], or could not be read at
    /// all. `detail` carries one of [`keys::UNRECOGNISED_REASONS`]. The
    /// wake says so on stderr as well as in the log.
    ScreenUnrecognised,
    /// A new swap record with room was seen, the resume recorded, and the
    /// resume keys were sent to the session's own pane; the hook exits 0.
    /// The only outcome that records a resume.
    ResumedKeys,
    /// A key could not be sent, or the session exited while they were sent.
    /// The commit is released, so the event stays armed. Never followed by
    /// exit 2.
    ResumeKeysFailed,
    /// A watch could not be set up or was lost: the hook cannot see a
    /// swap, so it stops without a resume.
    WatchLost,
    /// Logged only: a new record from before the stop; the wait goes on.
    SwapStale,
    /// Logged only: a new record onto a login with a full window; the wait
    /// goes on.
    SwapNoRoom,
    /// Logged only (issue #3850): `move-resume` sent one step's keys and
    /// waits for the pane's next draw. `keys_sent` counts every key sent
    /// so far and `detail` names the step (none for the resume keys). The
    /// walk's own line follows when it ends.
    KeysSent,
    /// No swap record with room before `MAX_WAIT` passed.
    NoCapacityTimeout,
    /// The user sent a prompt in the session while the hook waited.
    MovedOn,
    /// This limit event was already resumed with keys, or the session was
    /// resumed with keys after this hook started.
    Duplicate,
    /// Logged only (issue #2912): the session's record of earlier resumes
    /// could not be parsed, so it is read as no earlier resumes and the
    /// commit rewrites it. The resume itself goes on and is logged under
    /// its own outcome.
    SessionRecordReset,
    /// Logged only (issue #3392): `amplihack profile note-limit` could not
    /// be started, so the limit stop was not handed to the rotator (`detail`
    /// is one of [`LIMIT_NOTE_FAILURES`]). The run goes on to its own
    /// outcome: the wait, `duplicate`, or `watch-lost` with
    /// `not-interactive` (issue #3896). The rotator's own reading still
    /// moves the login.
    LimitNoteFailed,
    /// The payload had `stop_hook_active: true`.
    StopHookActive,
    /// The Claude Code session that started the hook has exited.
    SessionGone,
    /// No rotator runs, or its ledger cannot be read, when the hook starts:
    /// no swap can come, so the hook does not wait.
    RotatorDown,
    /// The resume state could not be read or written safely. Usually the
    /// run's own line, but it can also be logged alone before the run's own
    /// line: when the read before a wake fails (the session is still woken)
    /// or when a release fails after failed keys (the event stays used).
    GuardFailed,
    /// Auto-switch is off, at the start or when a swap record would have
    /// resumed the session. Always logged through [`Deps::log_existing`],
    /// so a host that never opted in gets no new folder or file (FS-5).
    Disabled,
    /// The stop's `error` is one of [`decide::NOT_LIMIT_ERRORS`], or the
    /// input was not a `StopFailure`. Logged with the reduced `error` value
    /// (issue #3172).
    NotLimit,
    /// The payload's `session_id` was missing, empty or oversized. Logged
    /// with `session=-` (issue #3172).
    BadSessionId,
    /// Standard input was not a readable hook payload of at most
    /// [`MAX_STDIN_BYTES`]. Logged (issue #3172).
    BadPayload,
    /// The hook panicked; the panic was caught and the hook exits 0. One
    /// attempt is made to log it, after the panic has unwound, so no lock is
    /// held (issue #3172).
    Panicked,
}

impl Outcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotResumed => "not-resumed",
            Self::PaneUnverified => "pane-unverified",
            Self::ScreenUnrecognised => "screen-unrecognised",
            Self::ResumedKeys => "resumed-keys",
            Self::ResumeKeysFailed => "resume-keys-failed",
            Self::WatchLost => "watch-lost",
            Self::SwapStale => "swap-stale",
            Self::SwapNoRoom => "swap-no-room",
            Self::KeysSent => "keys-sent",
            Self::NoCapacityTimeout => "no-capacity-timeout",
            Self::MovedOn => "moved-on",
            Self::Duplicate => "duplicate",
            Self::SessionRecordReset => "session-record-reset",
            Self::LimitNoteFailed => "limit-note-failed",
            Self::StopHookActive => "stop-hook-active",
            Self::SessionGone => "session-gone",
            Self::RotatorDown => "rotator-down",
            Self::GuardFailed => "guard-failed",
            Self::Disabled => "disabled",
            Self::NotLimit => "not-limit",
            Self::BadSessionId => "bad-session-id",
            Self::BadPayload => "bad-payload",
            Self::Panicked => "panicked",
        }
    }

    /// Whether this outcome wakes the session with exit 2 and the
    /// `RESUME_MSG` line: no keys were sent and nothing was recorded. One
    /// predicate drives both, so a new outcome cannot exit 2 without its
    /// message or print the message without exiting 2.
    pub fn wakes(self) -> bool {
        matches!(
            self,
            Self::NotResumed | Self::PaneUnverified | Self::ScreenUnrecognised
        )
    }

    /// 2 for the outcomes that wake the session (see [`Outcome::wakes`]);
    /// everything else, `ResumedKeys` included, is 0.
    pub fn exit_code(self) -> i32 {
        if self.wakes() { 2 } else { 0 }
    }
}

/// What ended one [`Deps::wait_event`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// `swap.json` was written, or the event queue overflowed: re-read it.
    Swap,
    /// A prompt marker was written: check whether the user moved on.
    Prompted,
    /// A waiter marker was written (only after [`Deps::arm_move`]): check
    /// whether a newer move-resume hook took over the session.
    Superseded,
    /// The Claude Code session exited.
    SessionGone,
    /// A watch is gone, or the wait failed.
    WatchLost,
    /// The lifetime cap passed.
    Deadline,
    /// The pane drew again (only after [`Deps::watch_pane`]): read its
    /// screen once more (issue #3850).
    Redrawn,
}

/// Everything `run_with` needs from the outside world.
pub trait Deps {
    /// Whether auto-switch is on for the profile root.
    fn auto_switch_on(&mut self) -> bool;
    /// Epoch seconds.
    fn now(&mut self) -> i64;
    /// The rotate ledger's last cycle, read at `now` (for the event key).
    fn read_cycle(&mut self, now: i64) -> Option<CycleStatus>;
    fn guard(&mut self) -> &mut dyn GuardStore;
    /// Records a decision, creating the resume folder when it is missing.
    /// Returns why no line was written; never prints, panics or changes the
    /// outcome. The caller records the first failure and reports it on
    /// stderr when the hook exits 0 (issue #3172).
    fn log(&mut self, now: i64, entry: &LogEntry) -> Result<(), LogWriteFailure>;
    /// As [`Deps::log`], but appends only to a resume folder that already
    /// exists and creates nothing; a missing folder is
    /// [`LogWriteFailure::DirMissing`]. Used for the early exits, so they
    /// create nothing on a host that never opted in to auto-switch (FS-5);
    /// the caller still records the failure.
    fn log_existing(&mut self, now: i64, entry: &LogEntry) -> Result<(), LogWriteFailure>;
    /// Whether no rotator can record a cycle (see
    /// [`rotator_status::rotator_down`]).
    fn rotator_down(&mut self, now: i64) -> bool;
    /// Sets up the watches on the swap record, the prompt markers and the
    /// session's process. An error means nothing can be waited on.
    fn arm(&mut self) -> io::Result<()>;
    /// As [`Deps::arm`], and also watches the waiter markers, so a
    /// move-resume hook learns that a newer one took over its session
    /// ([`Event::Superseded`]). The default arms only [`Deps::arm`]'s
    /// watches.
    fn arm_move(&mut self) -> io::Result<()> {
        self.arm()
    }
    /// Issue #3777: the inotify instances this user may still open,
    /// `fs.inotify.max_user_instances` less those open now, or `None` when
    /// either cannot be read. A `move-resume` hook reads it once, before it
    /// arms. The default, for stand-ins whose arming opens nothing, reports
    /// no limit.
    fn inotify_free(&mut self) -> Option<u64> {
        Some(u64::MAX)
    }
    /// Issue #3791: whether the Claude Code session that ran the hook is
    /// interactive. Both hooks read it once, right after the
    /// `stop_hook_active` check, and end at once with `watch-lost` and
    /// [`move_resume::NOT_INTERACTIVE`] when it is not, since a print-mode
    /// session does not exit while its async hooks run. A session whose
    /// kind cannot be read is not interactive. Issue #3896: the limit hook
    /// first hands a qualifying stop to the rotator ([`Deps::note_limit`]),
    /// since a print-mode session that no step supervisor runs
    /// ([`Deps::session_supervised`]) has no other witness. The default,
    /// for stand-ins that model an interactive session, reports one.
    fn session_interactive(&mut self) -> bool {
        true
    }
    /// Issue #3896: whether the session runs as an attempt under amplihack's
    /// step supervisor. The attempt's launch sets
    /// [`STEP_SUPERVISED_ENV`](amplihack_utils::rotator_status::note_limit::STEP_SUPERVISED_ENV)
    /// to its own process id, and the session is supervised only when its
    /// Claude process is that launch's child
    /// ([`print_mode::session_launched_by`]): a `claude` started from inside
    /// the step inherits the variable but is not the attempt, and the
    /// supervisor never sees its stop. The supervisor records its attempt's
    /// limit stops by the step's own rules (#3702, #3817), so a print-mode
    /// stop in that session is not handed on as well. Read only for a
    /// session that is not interactive. The default, for stand-ins, is no.
    fn session_supervised(&mut self) -> bool {
        false
    }
    /// Issue #3392: whether the session's login is `~/.claude`, the one the
    /// rotator moves: `CLAUDE_CONFIG_DIR` unset, empty or `$HOME/.claude`
    /// ([`decide::home_session`]). The default, for stand-ins, is no, so
    /// nothing is handed to the rotator.
    fn session_on_home(&mut self) -> bool {
        false
    }
    /// Issue #3392: hands the limit stop `stop` on the live login `login` to
    /// the rotator, by starting `amplihack profile note-limit`, which records
    /// it as a step's limit is recorded. It does not wait for the command.
    /// Called at most once per run: after the watches are armed for a
    /// session that waits, and (issue #3896) before the `duplicate` return
    /// at the duplicate check and before the `not-interactive` return of a
    /// print-mode session that no step supervisor runs. `Err` carries one
    /// of [`LIMIT_NOTE_FAILURES`].
    /// The default records nothing.
    fn note_limit(&mut self, _login: &str, _stop: &str) -> Result<(), &'static str> {
        Ok(())
    }
    /// Blocks until an event or `deadline` (epoch seconds). Before a
    /// successful [`Deps::arm`] it returns [`Event::WatchLost`].
    fn wait_event(&mut self, deadline: i64) -> Event;
    /// The swap record, read at `now`; `None` when missing or refused.
    fn read_swap(&mut self, now: i64) -> Option<SwapRecord>;
    /// When the session stopped, epoch seconds, from its transcript; `None`
    /// with no transcript or when it is refused. Never logged.
    fn stop_time(&mut self, transcript: Option<&Path>, start: i64) -> Option<i64>;
    /// The verdict on the session's tmux pane, taken now: the pane the
    /// session's environment names, or else the one pane on the session's
    /// terminal (see [`keys::check_pane_owned`]). Every refusal names
    /// itself, so no branch is silent.
    fn pane_check(&mut self) -> PaneCheck;
    /// Whether the proved `pane` is showing a screen the resume keys
    /// answer. Read once, after the pane is proved and before anything is
    /// typed; no screen text is returned.
    fn screen_check(&mut self, pane: &Pane) -> ScreenCheck;
    /// What the proved `pane` shows when a prompt marker is weighed: the
    /// stop line, another limit screen, something else, or nothing readable.
    /// Read once; no screen text is returned (#3771).
    fn prompt_screen(&mut self, pane: &Pane) -> PromptScreen;
    /// Sends one key to `pane`; an error when it was not delivered.
    fn send_keys(&mut self, pane: &Pane, key: Key) -> io::Result<()>;
    /// Whether the session still runs and `holder`, the process the pane
    /// check proved is reading the terminal ([`PaneCheck::Ready`]), is still
    /// that terminal's foreground process group. Checked without blocking,
    /// before each key (S4).
    fn session_alive_now(&mut self, holder: u32) -> bool;
    /// What the proved `pane` shows after a login move (issue #3777): one
    /// capture, matched and dropped. The default reads nothing and so sends
    /// no keys.
    fn move_screen(&mut self, _pane: &Pane) -> move_screen::MoveScreen {
        move_screen::MoveScreen::Unrecognised(keys::SCREEN_UNREADABLE)
    }
    /// Issue #3850: from now on, [`Deps::wait_event`] also ends with
    /// [`Event::Redrawn`] when the proved `pane` draws (see
    /// [`pane_watch`]). Called after a successful [`Deps::arm_move`]; an
    /// error means the pane's draws cannot be waited on. The default, for
    /// stand-ins that model no pane, cannot watch.
    fn watch_pane(&mut self, _pane: &Pane) -> io::Result<()> {
        Err(io::Error::from(io::ErrorKind::Unsupported))
    }
    /// Ends a watch [`Deps::watch_pane`] started; nothing when none runs.
    fn unwatch_pane(&mut self) {}
    /// Issue #3852: the link ([`keys::copy_link`]) of the pane the hook's
    /// environment names, and only when `pane` is `None` or that same
    /// pane. A copy is marked and followed under it. The default, for
    /// stand-ins that model no pane, has none.
    fn copy_link(&mut self, _pane: Option<&Pane>) -> Option<String> {
        None
    }
    /// Issue #3852: `[process id, start time]` of each process above the
    /// hook ([`keys::lineage`]). A copy is marked with the pane's holder
    /// from this list and followed only by a hook whose list holds it. The
    /// default, for stand-ins that model no processes, is empty, so no copy
    /// is marked or followed.
    fn lineage(&mut self) -> Vec<[u64; 2]> {
        Vec::new()
    }
}

/// Why [`send_resume`] stopped.
#[derive(Debug)]
pub struct SendFailed {
    /// Keys delivered before it stopped.
    pub sent: u8,
    /// The send that failed, or the session-gone reason.
    pub err: io::Error,
    /// The session had exited: nothing more was sent.
    pub session_gone: bool,
}

impl SendFailed {
    /// What the log's `detail` shows: `session-gone` or the error kind.
    pub fn detail(&self) -> String {
        if self.session_gone {
            SESSION_GONE.to_string()
        } else {
            format!("{:?}", self.err.kind())
        }
    }
}

/// Sends [`RESUME_KEYS`] to `pane` in order, checking before each that the
/// session still runs and that `holder`, the process the pane check proved
/// is reading the terminal, is still its foreground group and so not
/// suspended (S4). Stops at the first failure (D8); nothing is retried and
/// there is no other way to wake the session.
pub fn send_resume<D: Deps + ?Sized>(
    deps: &mut D,
    pane: &Pane,
    holder: u32,
) -> Result<(), SendFailed> {
    send_resume_affinity(deps, pane, holder, None)
}

/// [`send_resume`], with `continue` replaced by the warning text for
/// `affinity` when the swap record carries one that warns.
fn send_resume_affinity<D: Deps + ?Sized>(
    deps: &mut D,
    pane: &Pane,
    holder: u32,
    affinity: Option<Affinity>,
) -> Result<(), SendFailed> {
    for (sent, key) in (0u8..).zip(RESUME_KEYS) {
        let key = match (key, affinity) {
            (Key::LiteralContinue, Some(Affinity::Crossing)) => Key::LiteralCrossing,
            (Key::LiteralContinue, Some(Affinity::Unresolved)) => Key::LiteralUnresolved,
            _ => key,
        };
        if !deps.session_alive_now(holder) {
            return Err(SendFailed {
                sent,
                err: io::Error::other(SESSION_GONE),
                session_gone: true,
            });
        }
        if let Err(err) = deps.send_keys(pane, key) {
            return Err(SendFailed {
                sent,
                err,
                session_gone: false,
            });
        }
    }
    Ok(())
}

/// What a log line says beyond the keys, the outcome and the ledger at
/// the stop.
#[derive(Default)]
struct Note<'a> {
    swap: Option<&'a SwapRecord>,
    pane: Option<&'a Pane>,
    keys_sent: Option<u8>,
    detail: Option<String>,
}

/// A note naming only the swap record.
fn swap(r: &SwapRecord) -> Note<'_> {
    Note {
        swap: Some(r),
        ..Note::default()
    }
}

/// How this resume reaches the session.
enum Delivery {
    /// The pane is this session's own terminal and it is showing a screen
    /// the keys answer: type into it, while `holder`, the process the pane
    /// check proved is reading it, stays in the foreground.
    Keys { pane: Pane, holder: u32 },
    /// Type nothing. The session gets the exit-2 wake under this outcome,
    /// with this fixed `detail`.
    Wake(Outcome, Option<&'static str>),
}

/// Chooses the path for one resume, before any commit (D7), so a session
/// never gets both keys and an exit-2 wake. Each refusal is its own
/// outcome with its own reason, so the operator can tell "no tmux" from
/// "ownership unproven" from "that is not a screen the keys answer",
/// without reading the pane.
///
/// Nothing is typed until both questions are answered: the pane is this
/// session's terminal, and it is showing a prompt Escape and `continue`
/// are the right answer to. The holder the pane check proved goes with the
/// pane to the check before each key.
fn delivery<D: Deps + ?Sized>(deps: &mut D) -> Delivery {
    match deps.pane_check() {
        PaneCheck::None => Delivery::Wake(Outcome::NotResumed, Some(NO_PANE)),
        PaneCheck::Unverified(reason) => Delivery::Wake(Outcome::PaneUnverified, Some(reason)),
        PaneCheck::Ready { pane, holder } => match deps.screen_check(&pane) {
            ScreenCheck::Held => Delivery::Keys { pane, holder },
            ScreenCheck::Unrecognised(reason) => {
                Delivery::Wake(Outcome::ScreenUnrecognised, Some(reason))
            }
        },
    }
}

/// Whether another hook has resumed this session with keys since this hook
/// started: `event` has a marker, or the session's last resume is later
/// than `start`. These are the two rules [`GuardStore::commit`] applies,
/// read here without the lock and writing nothing, so a wake path refuses
/// only where a commit would also have refused (issue #3104).
fn claimed(guard: &mut dyn GuardStore, event: &str, session: &str, start: i64) -> io::Result<bool> {
    if guard.seen(event)? {
        return Ok(true);
    }
    Ok(guard.last_resume(session)?.is_some_and(|t| t > start))
}

/// The first log line this call could not write: its outcome and why.
type LogFailed = Cell<Option<(Outcome, LogWriteFailure)>>;

/// Whether `outcome` ends a call before the hook has anything to resume, so
/// its line goes only to an existing resume folder and creates nothing.
fn is_early_exit(outcome: Outcome) -> bool {
    matches!(
        outcome,
        Outcome::Disabled
            | Outcome::NotLimit
            | Outcome::BadSessionId
            | Outcome::BadPayload
            | Outcome::Panicked
    )
}

/// Writes `entry` and keeps the first failure in `failed`. A failure never
/// changes control flow.
///
/// The early exits ([`is_early_exit`]) write through [`Deps::log_existing`]
/// and so create no folder: a host that never opted in to auto-switch is
/// left as it is (FS-5). With no resume folder, every early exit, `disabled`
/// included, is recorded as `dir_missing`, which reaches stderr (A6).
fn record<D: Deps + ?Sized>(deps: &mut D, now: i64, entry: &LogEntry, failed: &LogFailed) {
    let written = if is_early_exit(entry.outcome) {
        deps.log_existing(now, entry)
    } else {
        deps.log(now, entry)
    };
    if let Err(reason) = written
        && failed.get().is_none()
    {
        failed.set(Some((entry.outcome, reason)));
    }
}

/// The line for a call that ends before any event exists: `event=-`, no
/// ledger fields, and `session=-` unless the session id is usable.
fn gate_line(session_id: Option<&str>, outcome: Outcome, error: String) -> LogEntry {
    let session = match session_id.filter(|s| session_id_ok(Some(s))) {
        Some(id) => session_key(id)[..LOG_KEY_CHARS].to_string(),
        None => "-".to_string(),
    };
    LogEntry {
        session,
        event: "-".to_string(),
        outcome,
        live: None,
        cycle: None,
        swap_seq: None,
        swap_live: None,
        pane: None,
        keys_sent: None,
        resumes: None,
        detail: None,
        error,
    }
}

/// Decides one hook invocation.
pub fn run_with<D: Deps + ?Sized>(input: &HookInput, deps: &mut D) -> Outcome {
    run_with_affinity(input, deps, &mut None, &Cell::new(None))
}

/// [`run_with`], also setting `affinity` to the organisation outcome of the
/// swap record this resume follows, and `log_failed` to the first line that
/// could not be written. Only a resume reads `affinity`; every other outcome
/// leaves it `None`.
///
/// Every call writes at least one line (issue #3172), the gate exits
/// included. Nothing is logged while this process holds the guard lock:
/// lines are written only after `commit` and `release` have returned, since
/// the log takes the same lock file and would otherwise wait on itself.
fn run_with_affinity<D: Deps + ?Sized>(
    input: &HookInput,
    deps: &mut D,
    affinity: &mut Option<Affinity>,
    log_failed: &LogFailed,
) -> Outcome {
    let enabled = deps.auto_switch_on();
    let HookInput::StopFailure {
        session_id,
        error,
        error_details,
        last_assistant_message,
        stop_hook_active,
        transcript_path,
        ..
    } = input
    else {
        let outcome = if enabled {
            Outcome::NotLimit
        } else {
            Outcome::Disabled
        };
        let now = deps.now();
        record(
            deps,
            now,
            &gate_line(None, outcome, String::new()),
            log_failed,
        );
        return outcome;
    };
    let (error, details, message) = (
        error.as_deref(),
        error_details.as_deref(),
        last_assistant_message.as_deref(),
    );
    // The only form of `error` that reaches a line: `[a-z_]`, never text.
    let error_field = reduce_error(error);
    let mut facts = Facts {
        enabled,
        limit: is_limit(error),
        session_ok: session_id_ok(session_id.as_deref()),
        stop_hook_active: *stop_hook_active == Some(true),
        duplicate: false,
    };
    let gate_exit = match gate(&facts) {
        Gate::Disabled => Some(Outcome::Disabled),
        Gate::NotLimit => Some(Outcome::NotLimit),
        Gate::BadSessionId => Some(Outcome::BadSessionId),
        _ => None,
    };
    if let Some(outcome) = gate_exit {
        let now = deps.now();
        let entry = gate_line(session_id.as_deref(), outcome, error_field);
        record(deps, now, &entry, log_failed);
        return outcome;
    }

    let session_id = session_id.as_deref().unwrap_or_default();
    // Issue #3706: the one model whose own limit the stop names, read once
    // and the text dropped. The resume then waits for a login with room for
    // that model; a stop that names none is judged as before.
    let model = decide::stop_model(message, details);
    let start = deps.now();
    let first = deps.read_cycle(start);
    let live_at_start = first.as_ref().and_then(|s| s.live.as_deref());
    let session = session_key(session_id);
    let stop_hook = gate(&facts) == Gate::StopHookActive;
    // D4: the record seen at the stop resumes only when it may itself be
    // after the stop (a swap between the stop and this read); otherwise only
    // a different one, newer than the stop, does. See `noted_after_stop`.
    // With `stop_hook_active` the hook never waits, so it reads neither
    // the transcript nor any guard state.
    let (stop, snapshot, resumed) = if stop_hook {
        (None, None, Ok(None))
    } else {
        let stop = deps.stop_time(transcript_path.as_deref(), start);
        let snapshot = deps.read_swap(start);
        // A swap at or before this session's last resume is never after
        // its stop, however close the times (see `after_stop_at`).
        (stop, snapshot, deps.guard().last_resume(&session))
    };
    // The login the session stopped on is part of the event: the same login
    // limited again is the same event, a limit after a swap is a new one.
    // When a swap noted at the start falls after the stop, the session
    // stopped on its outgoing login, not on the live one (#2235). With a
    // stop time the bound is `stop - 1`, which depends on neither this
    // hook's start nor past resumes, so every delivery of the same stop gets
    // the same key and a repeat is a duplicate (see `stopped_on_outgoing`).
    //
    // Issue #3896: with a stop time that rule reads no past resume, so a
    // failed read of the last resume leaves the login as it is. The
    // print-mode hand-off runs before that failure ends the run as
    // `guard-failed`, and must still see a stop on the outgoing login as
    // one. Without a stop time the rule needs the last resume; a failed
    // read keys on the live login, and no stop without a stop time is
    // handed on.
    let outgoing = snapshot.as_ref().is_some_and(|r| match (stop, &resumed) {
        (Some(_), _) => stopped_on_outgoing(r, start, stop, None),
        (None, Ok(resumed_at)) => stopped_on_outgoing(r, start, None, *resumed_at),
        (None, Err(_)) => false,
    });
    let key_login = if outgoing {
        snapshot.as_ref().map(|r| r.from_login.as_str())
    } else {
        live_at_start
    };
    let event = event_key(session_id, error, details, message, key_login);
    // Evidence for every line logged after the session record is read
    // (#2912). A `Cell` so the logging closure below reads the latest value
    // without taking the count as an argument at each call.
    let resumes: Cell<Option<u32>> = Cell::new(None);
    let note = |deps: &mut D, now: i64, outcome: Outcome, n: Note<'_>| {
        let entry = LogEntry {
            session: session[..LOG_KEY_CHARS].to_string(),
            event: event[..LOG_KEY_CHARS].to_string(),
            outcome,
            live: first.as_ref().and_then(|s| s.live.clone()),
            cycle: first.as_ref().and_then(|s| s.outcome.clone()),
            swap_seq: n.swap.map(|r| r.seq),
            swap_live: n.swap.map(|r| r.live_login.clone()),
            pane: n.pane.map(Pane::log_tag),
            keys_sent: n.keys_sent,
            resumes: resumes.get(),
            detail: n.detail,
            error: error_field.clone(),
        };
        record(deps, now, &entry, log_failed);
        outcome
    };
    let finish =
        |deps: &mut D, now: i64, outcome: Outcome| note(deps, now, outcome, Note::default());
    let moved = |detail: &str| Note {
        detail: Some(detail.to_string()),
        ..Note::default()
    };
    // Issue #3392: a limit stop on the live login of a `~/.claude` session
    // is handed to the rotator. A session that stopped on an outgoing login
    // (#2235) is not: the rotator has already left it. Nor is one with no
    // stop time: a swap just before the hook started could then be read as
    // after the stop, and the block written for the login the rotator moved
    // to. A failure is logged and the run goes on to its own outcome.
    // Issue #3896: called at three points, the print-mode return (for a
    // session no step supervisor runs), the duplicate return and the start
    // of the wait. No run reaches two of them, so each run hands the stop
    // on at most once.
    let hand_off_rule = |deps: &mut D| {
        facts.limit
            && stop.is_some()
            && live_at_start.is_some_and(|login| key_login == Some(login))
            && deps.session_on_home()
    };
    let hand_on = |deps: &mut D| {
        if hand_off_rule(deps)
            && let Some(login) = live_at_start
            && let Err(detail) = deps.note_limit(login, &decide::stop_text(message, details))
        {
            note(deps, start, Outcome::LimitNoteFailed, moved(detail));
        }
    };

    if stop_hook {
        return finish(deps, start, Outcome::StopHookActive);
    }
    // Issue #3791: a print-mode session has no screen to answer; the
    // launcher's own limit wait handles steps. A supervised step's launcher
    // records the limit itself, by the step's own rules (#3702, #3817), and
    // is left as the one writer (#3896).
    //
    // Issue #3977: a print-mode session that no step supervisor runs has no
    // other witness and no launcher to run it again on the next login. When
    // its stop is one the rotator is handed, it waits for the move as an
    // interactive session does and is woken by exit 2, never by keys
    // (`print`). Any other print-mode stop ends at once, as before.
    let print = !deps.session_interactive();
    let supervised = print && deps.session_supervised();
    if print && (supervised || !hand_off_rule(deps)) {
        // Issue #3994: an unsupervised limit stop on `~/.claude` that is not
        // handed on names the condition it failed, so the log shows why no
        // record was written. Every other case keeps `not-interactive`.
        let unmet = if supervised || !facts.limit || !deps.session_on_home() {
            None
        } else if stop.is_none() {
            Some(NO_STOP_TIME)
        } else if live_at_start.is_none() {
            Some(LIVE_LOGIN_UNKNOWN)
        } else {
            Some(OUTGOING_LOGIN)
        };
        let detail = Some(unmet.unwrap_or(move_resume::NOT_INTERACTIVE).to_string());
        return note(
            deps,
            start,
            Outcome::WatchLost,
            Note {
                detail,
                ..Note::default()
            },
        );
    }
    // A print-mode run that ends before its wait still hands its stop on,
    // as it did before it could wait (#3896).
    let end = |deps: &mut D, outcome: Outcome| {
        if print {
            hand_on(deps);
        }
        finish(deps, start, outcome)
    };
    // Checked here so a duplicate event exits at once; checked again before
    // a wake and under the lock by `commit`.
    match deps.guard().seen(&event) {
        Ok(seen) => facts.duplicate = seen,
        Err(_) => return end(deps, Outcome::GuardFailed),
    }
    // Read for the log only: no count refuses a resume (#2912).
    let record = match deps.guard().resumes(&session, start) {
        Ok(r) => r,
        Err(_) => return end(deps, Outcome::GuardFailed),
    };
    resumes.set(Some(record.count));
    if record.malformed {
        // Loud and at once, so an operator sees the damaged record even if
        // the wait that follows ends some other way. The commit rewrites
        // the file; nothing of its contents is logged.
        note(deps, start, Outcome::SessionRecordReset, Note::default());
    }
    let resumed_at = match resumed {
        Ok(t) => t,
        Err(_) => return end(deps, Outcome::GuardFailed),
    };
    if gate(&facts) == Gate::Duplicate {
        // Issue #3896: the first delivery may have been handled by a
        // release that handed nothing on, or its record may since be gone.
        // `note-limit` keeps a standing record as it is.
        hand_on(deps);
        return finish(deps, start, Outcome::Duplicate);
    }
    if deps.rotator_down(start) {
        return end(deps, Outcome::RotatorDown);
    }

    // Lets the prompt hook record a prompt even during the first-ever wait,
    // and makes the `prompted/` directory the hook watches.
    if deps.guard().prepare(start).is_err() {
        return end(deps, Outcome::GuardFailed);
    }
    // A prompt sent after the hook started means the session went on
    // without it. The hook's own wake is not a prompt, so it never counts.
    //
    // The `UserPromptSubmit` hook writes the marker for every prompt, and
    // its payload does not say whether a person or Claude Code's own
    // automatic continue sent it (#3771). An automatic continue that a
    // login change stops leaves the pane at `send a prompt to continue`,
    // and a call stopped at a spend limit leaves it at the spend-limit line
    // above an empty prompt (#3784). Both are stop lines.
    //
    // The marker is written when the prompt is submitted, before Claude
    // Code acts on it, and the file watch wakes this hook within
    // milliseconds. Nothing orders that wake after the stop line is drawn,
    // so the read at the prompt event must not need the stop line: a proved
    // pane still at any limit screen keeps the wait (`at_resume` false). The
    // re-check before a resume (`at_resume` true) comes on a later swap
    // event and keeps going while the stop line or the spend-limit menu
    // shows. Nothing orders the swap after the stop line either: a hand
    // `profile switch` writes its record just after the credentials move,
    // so the swap can arrive while the pane still shows only the menu. Bare
    // usage-limit text is a move-on at the re-check, because it can stay in
    // view above a turn a person started. Nothing shows that Claude Code
    // clears the stop line or the menu when a person sends a prompt, so
    // each holds only with no conversation turn below it on screen
    // (`keys::prompt_screen`): a stop line above `> continue` and a running
    // turn reads as limit text, and the re-check ends the wait rather than
    // send Escape into that turn.
    // Each check reads the screen once. `Some(detail)` is a move-on and
    // names which branch decided it (`MOVED_ON_REASONS`).
    let moved_on = |deps: &mut D, at_resume: bool| -> io::Result<Option<&'static str>> {
        let prompted = deps
            .guard()
            .prompted_at(&session)
            .map(|t| t.is_some_and(|t| t > start))?;
        if !prompted {
            return Ok(None);
        }
        let pane = match deps.pane_check() {
            PaneCheck::Ready { pane, .. } => pane,
            PaneCheck::None => return Ok(Some(NO_PANE)),
            PaneCheck::Unverified(reason) => return Ok(Some(reason)),
        };
        Ok(match (deps.prompt_screen(&pane), at_resume) {
            // The account-change menu (#3771) is no move-on either: the
            // session waits there, and the screen check before the keys
            // refuses it, so nothing is typed into it.
            (PromptScreen::Stopped | PromptScreen::Menu | PromptScreen::ExitMenu, _)
            | (PromptScreen::Limit, false) => None,
            (PromptScreen::Unreadable, _) => Some(keys::SCREEN_UNREADABLE),
            (PromptScreen::Other, false) => Some(LIMIT_SCREEN_GONE),
            (PromptScreen::Limit | PromptScreen::Other, true) => Some(STOP_LINE_ABSENT),
        })
    };

    if let Err(e) = deps.arm() {
        if print {
            hand_on(deps);
        }
        let n = Note {
            detail: Some(format!("{:?}", e.kind())),
            ..Note::default()
        };
        return note(deps, start, Outcome::WatchLost, n);
    }
    // Handed on after the watches are armed, so the swap it brings is not
    // missed, and before the first read.
    hand_on(deps);
    let deadline = start.saturating_add(MAX_WAIT.as_secs() as i64);
    // The last record logged as stale or full, so a rewrite of it is not
    // logged again.
    let mut logged: Option<SwapRecord> = None;
    // The record is read once after arming, before any wait (D10): a swap
    // written before the watch existed is not missed.
    let mut woke = Event::Swap;
    let (now, record) = loop {
        let now = deps.now();
        match woke {
            Event::Swap => {
                if let Some(r) = deps.read_swap(now) {
                    let judged =
                        judge_model_at(snapshot.as_ref(), &r, start, stop, resumed_at, model);
                    let skipped = match judged {
                        Judgement::Resume => break (now, r),
                        Judgement::Same => None,
                        Judgement::Stale => Some(Outcome::SwapStale),
                        Judgement::NoRoom => Some(Outcome::SwapNoRoom),
                    };
                    if let Some(outcome) = skipped
                        && logged.as_ref() != Some(&r)
                    {
                        note(deps, now, outcome, swap(&r));
                        logged = Some(r);
                    }
                }
            }
            Event::Prompted => match moved_on(deps, false) {
                Ok(None) => {}
                Ok(Some(why)) => return note(deps, now, Outcome::MovedOn, moved(why)),
                Err(_) => return finish(deps, now, Outcome::GuardFailed),
            },
            // Only `arm_move` watches the waiter markers, and only the move
            // path watches the pane.
            Event::Superseded | Event::Redrawn => {}
            Event::SessionGone => return finish(deps, now, Outcome::SessionGone),
            Event::WatchLost => return finish(deps, now, Outcome::WatchLost),
            Event::Deadline => return finish(deps, now, Outcome::NoCapacityTimeout),
        }
        woke = deps.wait_event(deadline);
    };

    if !deps.auto_switch_on() {
        return note(deps, now, Outcome::Disabled, swap(&record));
    }
    match moved_on(deps, true) {
        Ok(None) => {}
        Ok(Some(why)) => {
            let n = Note {
                detail: Some(why.to_string()),
                ..swap(&record)
            };
            return note(deps, now, Outcome::MovedOn, n);
        }
        Err(_) => return note(deps, now, Outcome::GuardFailed, swap(&record)),
    }
    // D7: the path is chosen first, so a session never gets both keys and
    // an exit-2 wake. Only the keys path records a resume (#3104).
    // Issue #3977: a print-mode session has no screen, so it is woken by
    // exit 2 alone, whatever pane its environment names.
    let delivered = if print {
        Delivery::Wake(Outcome::NotResumed, Some(move_resume::NOT_INTERACTIVE))
    } else {
        delivery(deps)
    };
    let (pane, holder) = match delivered {
        Delivery::Keys { pane, holder } => (pane, holder),
        Delivery::Wake(outcome, reason) => {
            // The wake reaches no session held on the menu, so nothing is
            // recorded and the event stays armed for the next room event.
            // A session another hook has just resumed with keys is not
            // woken into its running turn.
            match claimed(deps.guard(), &event, &session, start) {
                Ok(false) => {}
                Ok(true) => return note(deps, now, Outcome::Duplicate, swap(&record)),
                // Logged alone, and the session is still woken: a wake
                // types and records nothing, so it cannot repeat a resume
                // with keys, and leaving the session stopped is worse.
                Err(_) => {
                    note(deps, now, Outcome::GuardFailed, swap(&record));
                }
            }
            // The swap that woke this wait carries its own organisation
            // outcome (#2136). Nothing else is consulted.
            *affinity = record.affinity.filter(|a| a.warning().is_some());
            let n = Note {
                detail: reason.map(str::to_string),
                ..swap(&record)
            };
            return note(deps, now, outcome, n);
        }
    };
    // Claimed before the first key, so only one hook types into a session
    // for an event.
    let committed_at = now;
    match deps.guard().commit(&event, &session, start, committed_at) {
        Ok(()) => {}
        Err(e) => {
            let outcome = match e {
                CommitError::Duplicate => Outcome::Duplicate,
                CommitError::Io => Outcome::GuardFailed,
            };
            return note(deps, now, outcome, swap(&record));
        }
    }
    *affinity = record.affinity.filter(|a| a.warning().is_some());
    let (outcome, keys_sent, detail) = match send_resume_affinity(deps, &pane, holder, *affinity) {
        Ok(()) => (Outcome::ResumedKeys, RESUME_KEYS.len() as u8, None),
        Err(f) => (Outcome::ResumeKeysFailed, f.sent, Some(f.detail())),
    };
    // Keys that did not all arrive are no resume: the claim is taken back
    // before any line is logged, so nothing is logged under the guard lock.
    let released = outcome != Outcome::ResumeKeysFailed
        || deps.guard().release(&event, &session, committed_at).is_ok();
    let now = deps.now();
    if !released {
        // The event stays used, as it would have before #3104.
        note(deps, now, Outcome::GuardFailed, swap(&record));
    }
    let n = Note {
        swap: Some(&record),
        pane: Some(&pane),
        keys_sent: Some(keys_sent),
        detail,
    };
    note(deps, now, outcome, n)
}

/// Reads at most `MAX_STDIN_BYTES` of payload from `stdin`, decides, and
/// writes `RESUME_MSG` to `stderr` for every outcome [`Outcome::wakes`]
/// holds for, preceded by the swap record's organisation warning when it
/// has one (#2136), and, for `ScreenUnrecognised` alone, by
/// [`UNRECOGNISED_MSG`], so a refusal to type reaches the model and not
/// only the log. These wakes record nothing (#3104). On `ResumedKeys` the
/// warning went with the keys instead. Returns the exit code: 2 for those
/// outcomes, 0 otherwise, including after keys were sent, for an oversized
/// or malformed payload (`bad-payload`) and for a panic (`panicked`).
///
/// When a log line could not be written and the exit code is 0, one fixed
/// line naming the outcome and the [`LogWriteFailure`] token goes to stderr
/// (issue #3172). On exit 2 stderr goes to the model, so it carries the wake
/// text alone.
pub fn run_with_io<D: Deps + ?Sized>(
    stdin: impl Read,
    stderr: &mut dyn Write,
    deps: &mut D,
) -> i32 {
    let mut affinity = None;
    let log_failed: LogFailed = Cell::new(None);
    let decided = catch_unwind(AssertUnwindSafe(|| {
        let raw = read_bounded(stdin, MAX_STDIN_BYTES).ok()?;
        if raw.len() as u64 > MAX_STDIN_BYTES {
            return None;
        }
        let input: HookInput = serde_json::from_slice(&raw).ok()?;
        Some(run_with_affinity(&input, deps, &mut affinity, &log_failed))
    }));
    // Logged here, after `catch_unwind` has returned, so an unwound panic
    // holds no lock. One attempt; a second panic is caught and ends here.
    let late = match decided {
        Ok(None) => Some(Outcome::BadPayload),
        Err(_) => Some(Outcome::Panicked),
        Ok(Some(_)) => None,
    };
    if let Some(outcome) = late {
        let _ = catch_unwind(AssertUnwindSafe(|| {
            let now = deps.now();
            record(
                deps,
                now,
                &gate_line(None, outcome, String::new()),
                &log_failed,
            );
        }));
    }
    let code = exit_and_wake(decided, affinity, stderr);
    if code == 0
        && let Some((outcome, reason)) = log_failed.get()
    {
        let see = if reason.marker_written() {
            "; see resume/log-write-failed"
        } else {
            ""
        };
        let _ = writeln!(
            stderr,
            "amplihack limit-resume: the resume.log line for outcome={} was not written \
             (reason={}){see}",
            outcome.as_str(),
            reason.as_str()
        );
        let _ = stderr.flush();
    }
    code
}

/// The exit code for `decided`, writing the wake text to `stderr` for the
/// outcomes that wake the session.
fn exit_and_wake(
    decided: std::thread::Result<Option<Outcome>>,
    affinity: Option<Affinity>,
    stderr: &mut dyn Write,
) -> i32 {
    match decided {
        Ok(Some(outcome)) if outcome.wakes() => {
            // Exit 2 alone wakes the session, so a failed write still
            // exits 2. Nothing was recorded for this wake.
            if outcome == Outcome::ScreenUnrecognised {
                let _ = writeln!(stderr, "{UNRECOGNISED_MSG}");
            }
            if let Some(text) = affinity.and_then(Affinity::warning) {
                let _ = writeln!(stderr, "{text}");
            }
            let _ = writeln!(stderr, "{RESUME_MSG}");
            let _ = stderr.flush();
            outcome.exit_code()
        }
        Ok(Some(outcome)) => outcome.exit_code(),
        Ok(None) | Err(_) => 0,
    }
}

/// Whether `dir` may be watched (S2): a real directory, not a symlink,
/// owned by the current user and not writable by the group or others.
/// Never changes anything.
pub fn check_watch_dir(dir: &Path) -> io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    let m = std::fs::symlink_metadata(dir)?;
    if m.file_type().is_symlink() || !m.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "is not a real directory",
        ));
    }
    if m.uid() != euid() || m.mode() & 0o022 != 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "is not private to the current user",
        ));
    }
    Ok(())
}

/// The prompt markers' directory, `<root>/.auto-switch.d/resume/prompted`.
fn prompted_dir(root: &Path) -> PathBuf {
    root.join(".auto-switch.d").join("resume").join("prompted")
}

/// The move-resume waiter markers' directory,
/// `<root>/.auto-switch.d/resume/waiting` (issue #3777).
fn waiting_dir(root: &Path) -> PathBuf {
    root.join(".auto-switch.d").join("resume").join("waiting")
}

impl SystemDeps {
    /// Leaves the fixed-name `log-write-failed` marker for a line that was
    /// not written; [`log::mark_failure`] writes only into a private resume
    /// folder. Returns `written` unchanged.
    fn mark(
        &self,
        now: i64,
        outcome: Outcome,
        written: Result<(), LogWriteFailure>,
    ) -> Result<(), LogWriteFailure> {
        if let Err(reason) = written {
            log::mark_failure(&self.guard.resume_dir(), now, outcome, reason);
        }
        written
    }

    /// Sets up the waiter on the swap record, the prompt markers and, for
    /// `waiting` (the move-resume hook's waiter markers), a third watch,
    /// whose events are [`Event::Superseded`].
    fn arm_with(&mut self, waiting: Option<PathBuf>) -> io::Result<()> {
        let rotate = rotate_dir(&self.root);
        let prompted = prompted_dir(&self.root);
        check_watch_dir(&rotate)?;
        check_watch_dir(&prompted)?;
        if let Some(dir) = &waiting {
            check_watch_dir(dir)?;
        }
        // S5: init adopts orphans, so a parent of 1 is no session.
        if self.parent == 1 {
            return Err(io::Error::other("the session has already exited"));
        }
        let mut watches = vec![
            Watch {
                dir: rotate,
                name: Some(SWAP_FILE),
                mask: SWAP_MASK,
            },
            Watch {
                dir: prompted,
                name: None,
                mask: PROMPT_MASK,
            },
        ];
        if let Some(dir) = waiting {
            watches.push(Watch {
                dir,
                name: None,
                mask: PROMPT_MASK,
            });
        }
        let waiter = Waiter::new(&watches, self.parent)?;
        // S5: the pidfd names the session only while it is still the
        // parent; checked after it is open, so a reused pid cannot pass.
        if std::os::unix::process::parent_id() != self.parent {
            return Err(io::Error::other("the session has already exited"));
        }
        self.waiter = Some(waiter);
        self.watches = watches;
        Ok(())
    }
}

/// The real environment for a resolved profile root.
struct SystemDeps {
    root: PathBuf,
    guard: FsGuard,
    /// The hook's parent when it started: the process through which Claude
    /// Code ran the hook command, not Claude Code itself (#3156). Its pidfd
    /// ends the wait when it exits. The pane check does not consult it.
    parent: u32,
    /// `$TMUX_PANE` when the hook started, if it is a pane id under `$TMUX`.
    /// When it is `None`, [`Deps::pane_check`] looks the pane up by the
    /// session's terminal instead; either pane is proved to be this
    /// session's terminal before anything is typed.
    pane: Option<Pane>,
    /// [`keys::copy_link`] of `$TMUX` and `$TMUX_PANE` when the hook started.
    copy_link: Option<String>,
    /// Set by [`Deps::arm`].
    waiter: Option<Waiter>,
    /// The watches [`Deps::arm`] set, kept so [`Deps::watch_pane`] can
    /// add the pane's draws to the same wait.
    watches: Vec<Watch>,
    /// Set by [`Deps::watch_pane`].
    pane_watch: Option<pane_watch::PaneWatch>,
    /// Issue #3392: the session's login is `~/.claude`
    /// ([`decide::home_session`]), read when the hook started.
    home_session: bool,
    /// The hook's own `$CLAUDE_CODE_ENTRYPOINT` when it started (#3791).
    /// Claude Code sets it at run time when its launcher did not, so it is
    /// in the hook's environment but not in the Claude process's
    /// `/proc/<pid>/environ`.
    entrypoint: Option<std::ffi::OsString>,
    /// Issue #3896: the launch named by the hook's own
    /// `$AMPLIHACK_STEP_SUPERVISED` when it started, if it names one
    /// ([`Deps::session_supervised`]).
    supervisor: Option<u32>,
}

impl Deps for SystemDeps {
    fn auto_switch_on(&mut self) -> bool {
        rotator_status::auto_switch_on(&self.root)
    }

    fn now(&mut self) -> i64 {
        epoch_now()
    }

    fn read_cycle(&mut self, now: i64) -> Option<CycleStatus> {
        rotator_status::read_cycle(&self.root, now)
    }

    fn guard(&mut self) -> &mut dyn GuardStore {
        &mut self.guard
    }

    fn log(&mut self, now: i64, entry: &LogEntry) -> Result<(), LogWriteFailure> {
        let written = match self.guard.ensure_resume_dir() {
            Ok(dir) => log::append(&dir, &log::format_line(now, entry)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Err(LogWriteFailure::DirMissing),
            Err(_) => Err(LogWriteFailure::DirUnprivate),
        };
        self.mark(now, entry.outcome, written)
    }

    fn log_existing(&mut self, now: i64, entry: &LogEntry) -> Result<(), LogWriteFailure> {
        let written = match self.guard.existing_resume_dir() {
            // Never created here (FS-5); `record` decides what a missing
            // folder means for the outcome.
            Ok(None) => Err(LogWriteFailure::DirMissing),
            Ok(Some(dir)) => log::append(&dir, &log::format_line(now, entry)),
            Err(_) => Err(LogWriteFailure::DirUnprivate),
        };
        self.mark(now, entry.outcome, written)
    }

    fn rotator_down(&mut self, now: i64) -> bool {
        rotator_status::rotator_down(&self.root, now)
    }

    fn arm(&mut self) -> io::Result<()> {
        self.arm_with(None)
    }

    fn arm_move(&mut self) -> io::Result<()> {
        let waiting = waiting_dir(&self.root);
        self.arm_with(Some(waiting))
    }

    fn inotify_free(&mut self) -> Option<u64> {
        inotify_room::free_instances()
    }

    fn session_interactive(&mut self) -> bool {
        print_mode::session_interactive(
            &keys::ProcFs,
            self.parent,
            amplihack_utils::secure_files::euid(),
            self.entrypoint.as_deref(),
        )
    }

    fn session_supervised(&mut self) -> bool {
        self.supervisor.is_some_and(|launcher| {
            print_mode::session_launched_by(
                &keys::ProcFs,
                self.parent,
                amplihack_utils::secure_files::euid(),
                launcher,
            )
        })
    }

    fn session_on_home(&mut self) -> bool {
        self.home_session
    }

    fn note_limit(&mut self, login: &str, stop: &str) -> Result<(), &'static str> {
        crate::limit_note::note(&self.root, login, stop)
    }

    fn wait_event(&mut self, deadline: i64) -> Event {
        let Some(waiter) = self.waiter.as_mut() else {
            return Event::WatchLost;
        };
        // Capped at MAX_WAIT: a clock set back must not stretch the wait
        // past the hook's own timeout.
        let left = u64::try_from(deadline.saturating_sub(epoch_now()))
            .unwrap_or(0)
            .min(MAX_WAIT.as_secs());
        // A deadline the clock cannot represent cannot be waited on.
        let Some(until) = Instant::now().checked_add(Duration::from_secs(left)) else {
            return Event::WatchLost;
        };
        match waiter.wait(until) {
            Ok(Woke::File(1)) => Event::Prompted,
            // Watch 2 exists only after `arm_move`.
            Ok(Woke::File(2)) => Event::Superseded,
            // An overflow may have dropped a write of the record.
            Ok(Woke::File(_) | Woke::Overflow) => Event::Swap,
            Ok(Woke::ProcessGone) => Event::SessionGone,
            // The pane's pipe is the waiter's interrupt descriptor, which
            // ends a wait as a deadline does; before the deadline it is a
            // draw.
            Ok(Woke::Deadline) if self.pane_watch.is_some() && epoch_now() < deadline => {
                Event::Redrawn
            }
            Ok(Woke::Deadline) => Event::Deadline,
            Ok(Woke::Lost(_)) | Err(_) => Event::WatchLost,
        }
    }
    fn read_swap(&mut self, now: i64) -> Option<SwapRecord> {
        swap_record::read_swap(&self.root, now)
    }

    fn stop_time(&mut self, transcript: Option<&Path>, start: i64) -> Option<i64> {
        transcript.and_then(|p| swap_record::read_stop_time(p, start))
    }

    fn pane_check(&mut self) -> PaneCheck {
        keys::check_pane_owned(self.pane.as_ref())
    }

    fn screen_check(&mut self, pane: &Pane) -> ScreenCheck {
        keys::screen_of(pane)
    }

    fn prompt_screen(&mut self, pane: &Pane) -> PromptScreen {
        keys::prompt_screen_of(pane)
    }

    fn move_screen(&mut self, pane: &Pane) -> move_screen::MoveScreen {
        keys::move_screen_of(pane)
    }

    fn watch_pane(&mut self, pane: &Pane) -> io::Result<()> {
        if self.waiter.is_none() {
            return Err(io::Error::other("nothing is armed"));
        }
        let dir = self.guard.ensure_resume_dir()?;
        let watch = pane_watch::PaneWatch::start(pane, &dir)?;
        let waiter = Waiter::with_interrupt(&self.watches, self.parent, watch.fd())?;
        // S5, as in `arm_with`: the new pidfd names the session only while
        // it is still the parent.
        if std::os::unix::process::parent_id() != self.parent {
            return Err(io::Error::other("the session has already exited"));
        }
        self.waiter = Some(waiter);
        self.pane_watch = Some(watch);
        Ok(())
    }

    fn unwatch_pane(&mut self) {
        self.pane_watch = None;
    }

    fn copy_link(&mut self, pane: Option<&Pane>) -> Option<String> {
        if pane.is_some() && pane != self.pane.as_ref() {
            return None;
        }
        self.copy_link.clone()
    }

    fn lineage(&mut self) -> Vec<[u64; 2]> {
        keys::lineage()
    }

    fn send_keys(&mut self, pane: &Pane, key: Key) -> io::Result<()> {
        keys::tmux_send(pane, key)
    }

    fn session_alive_now(&mut self, holder: u32) -> bool {
        match &self.waiter {
            // S4: alive, and the holder the pane check proved is still in
            // the foreground, so a Ctrl-Z between keys stops the rest from
            // reaching the shell. The hook's parent is never the terminal's
            // foreground group (#3156), so it is not the process asked.
            Some(w) => w.process_alive() && keys::foreground_now(holder),
            // Without the pidfd the session's liveness is unproven (a pid
            // can be reused), so no key is sent.
            None => false,
        }
    }
}

/// Notes a user prompt in `session_id` for a waiting `limit-resume` hook.
/// Called by the `UserPromptSubmit` hook with the resolved profile root;
/// silent and never fails. It takes the commit lock only to follow a copy
/// marked for its own tmux pane by its own Claude Code process (issue
/// #3852), and then tries for it once, without waiting
/// ([`PROMPT_LOCK_TIMEOUT`] is zero). It writes
/// nothing unless `<root>/.auto-switch.d/resume/` already exists and is
/// private.
pub fn record_prompt(root: &Path, session_id: Option<&str>) {
    let var = |k: &str| std::env::var(k).ok();
    let link = keys::copy_link(var("TMUX").as_deref(), var("TMUX_PANE").as_deref());
    let lineage = if link.is_some() {
        keys::lineage()
    } else {
        Vec::new()
    };
    record_prompt_in_pane_at(root, session_id, link.as_deref(), &lineage, epoch_now());
}

/// [`record_prompt`] for a given profile root and time.
pub fn record_prompt_at(root: &Path, session_id: Option<&str>, now: i64) {
    record_prompt_in_pane_at(root, session_id, None, &[], now);
}

/// How long the `UserPromptSubmit` hook waits for the commit lock to follow
/// a copy (issue #3852): not at all. The lock is tried once with `LOCK_NB`
/// (a zero timeout makes [`amplihack_utils::secure_files::lock_exclusive_timeout`]
/// try once and never sleep), so the prompt path has no timer, retry or
/// sleep. Only the copied session's own prompt ever asks for the lock
/// ([`GuardStore::follow_copy`] checks the marker's process before it
/// locks), and the lock is otherwise held only for a commit's few file
/// writes. When it is held, the prompt is still recorded and the session's
/// next `move-resume` hook, which follows the copy at its start, moves the
/// records instead.
pub const PROMPT_LOCK_TIMEOUT: std::time::Duration = std::time::Duration::ZERO;

/// [`record_prompt_at`] in the tmux pane named by `link`
/// ([`keys::copy_link`]), from a hook whose ancestors are `lineage`
/// ([`keys::lineage`]). Issue #3852: when a move-resume hook copied a
/// session run by one of those processes to a new conversation id in that
/// pane, the records of that session first move to this one
/// ([`GuardStore::follow_copy`]), so the prompt is weighed against them.
pub fn record_prompt_in_pane_at(
    root: &Path,
    session_id: Option<&str>,
    link: Option<&str>,
    lineage: &[[u64; 2]],
    now: i64,
) {
    if let Some(id) = session_id.filter(|id| session_id_ok(Some(id))) {
        let mut guard = FsGuard::with_lock_timeout(root, PROMPT_LOCK_TIMEOUT);
        let session = session_key(id);
        if let Some(link) = link {
            let _ = guard.follow_copy(link, &session, lineage, now);
        }
        let _ = guard.record_prompt(&session, now);
    }
}

fn epoch_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// The `limit-resume` subcommand. Exits 0 at once, without reading stdin,
/// when the profile root cannot be resolved safely, with one fixed line on
/// stderr, the only record such a call can leave (issue #3172). Panics are
/// silenced and become exit 0.
pub fn run(stdin: impl Read) -> i32 {
    match system_deps("limit-resume") {
        Some(mut deps) => run_with_io(stdin, &mut std::io::stderr().lock(), &mut deps),
        None => 0,
    }
}

/// The `move-resume` subcommand (issue #3777), a `Stop` hook: see
/// [`move_resume`]. Always exits 0.
pub fn run_move(stdin: impl Read) -> i32 {
    match system_deps("move-resume") {
        Some(mut deps) => move_resume::run_with_io(stdin, &mut std::io::stderr().lock(), &mut deps),
        None => 0,
    }
}

/// The real environment, or `None` with one fixed stderr line when the
/// profile root cannot be resolved safely (issue #3172). Panics are
/// silenced.
fn system_deps(name: &str) -> Option<SystemDeps> {
    std::panic::set_hook(Box::new(|_| {}));
    let Ok(Some(root)) = catch_unwind(rotator_status::resolve_root) else {
        let _ = writeln!(
            std::io::stderr().lock(),
            "amplihack {name}: the profile root could not be resolved \
             (reason=no_profile_root); no resume.log line was written"
        );
        return None;
    };
    Some(SystemDeps::at(&root))
}

/// The real environment for the profile root `root`: the one the hook
/// subcommands run with, built from this process's `$TMUX`, `$TMUX_PANE`
/// and `$CLAUDE_CODE_ENTRYPOINT`, with this process's parent as the
/// session. Public so a test can drive the real pane watch
/// ([`Deps::watch_pane`], [`Deps::wait_event`], [`Deps::unwatch_pane`])
/// against a stand-in `tmux` in a child process with its own environment.
pub fn system_deps_at(root: &Path) -> impl Deps + use<> {
    SystemDeps::at(root)
}

impl SystemDeps {
    /// See [`system_deps_at`].
    fn at(root: &Path) -> Self {
        let var = |k: &str| std::env::var(k).ok();
        Self {
            guard: FsGuard::new(root),
            root: root.to_path_buf(),
            parent: std::os::unix::process::parent_id(),
            pane: Pane::parse(var("TMUX").as_deref(), var("TMUX_PANE").as_deref()),
            copy_link: keys::copy_link(var("TMUX").as_deref(), var("TMUX_PANE").as_deref()),
            waiter: None,
            watches: Vec::new(),
            pane_watch: None,
            home_session: decide::home_session(
                std::env::var_os("CLAUDE_CONFIG_DIR").as_deref(),
                std::env::var_os("HOME").as_deref().map(Path::new),
            ),
            entrypoint: std::env::var_os("CLAUDE_CODE_ENTRYPOINT"),
            supervisor: std::env::var_os(note_limit::STEP_SUPERVISED_ENV)
                .as_deref()
                .and_then(note_limit::step_supervisor),
        }
    }
}
