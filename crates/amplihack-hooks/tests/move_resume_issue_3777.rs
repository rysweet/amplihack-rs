//! Issue #3777: `amplihack-hooks move-resume`, the `Stop` hook that goes on
//! with a session a rotator login move stopped. Events and screens are
//! scripted stand-ins: no real waiting, no files, no tmux.
//!
//! Cases from the issue:
//! - `Continue, and don't ask again` selected after a rotator move between
//!   plan logins: Enter, then, after the pane draws the confirmation
//!   screen (#3850), Enter on `Continue`.
//! - `Exit Claude Code` selected: the cursor moves up and no Enter is sent
//!   until a later draw shows it on the target, as the recorded keys show.
//! - a hand switch or an overflow move: no keys.
//! - an unproven screen: zero keys and `screen-unrecognised` with a detail.
//! - `nothing was sent` with a qualifying move: `resumed-keys` once.
//! - a move made while the session was idle: deferred, then answered by the
//!   next hook when that turn was refused, after the rotator has recorded
//!   a later quiet cycle; a deferral that no longer qualifies is logged.
//! - a refused turn that ends after later quiet cycles: still answered, as
//!   the swap record, not the last cycle, says the rotator made the move.
//! - the path writes no limit accounting and never exits 2.
//! - two `Stop`s with no prompt between them: the newer hook supersedes the
//!   older, so one hook per session waits.
//! - too few free inotify instances for the user, or none counted: the hook
//!   does not arm, leaves an older waiter in place and logs why.

use amplihack_hooks::limit_resume::decide::{event_key, move_event_key, session_key};
use amplihack_hooks::limit_resume::guard::{CommitError, GuardStore, Resumes};
use amplihack_hooks::limit_resume::keys::{
    Key, Pane, PaneCheck, PromptScreen, RESUME_KEYS, SCREEN_UNKNOWN, SCREEN_UNREADABLE,
    ScreenCheck, copy_link,
};
use amplihack_hooks::limit_resume::log::{LogEntry, LogWriteFailure};
use amplihack_hooks::limit_resume::move_resume::{
    CONFIRM_ANSWERED, CONFIRM_MOVED, DEFERRAL_DROPPED, DRAWS_SPENT, INOTIFY_LOW, INOTIFY_RESERVE,
    INOTIFY_UNKNOWN, MAX_DRAWS, MAX_PROMPT_DRAWS, MENU_ANSWERED, MENU_MOVED, MOVE_DEFERRED,
    NOT_INTERACTIVE, SUPERSEDED, qualifies, run_with_io,
};
use amplihack_hooks::limit_resume::move_screen::{
    AT_PROMPT, CONFIRM_UNPROVEN, Choice, MoveScreen, SELECTION_UNPROVEN, TURN_RUNNING, classify,
};
use amplihack_hooks::limit_resume::{Deps, Event, Outcome};
use amplihack_utils::rotator_status::CycleStatus;
use amplihack_utils::rotator_status::swap_record::{
    API_KEY_TIER, OverflowTarget, SwapReading, SwapRecord,
};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io;
use std::path::Path;

const START: i64 = 1_792_592_000;
const SESSION_ID: &str = "8f0d7c1e-move";
const TMUX: &str = "/tmp/tmux-1000/default,4242,0";
const HOLDER: u32 = 31_337;

// ── Screens (written by hand, not captured from a live session) ────────────

const NOTHING_SENT: &str = "\
> refactor the parser
● Reading src/parser.rs
  This session belongs to another account, so nothing was sent.
────────────────────────────────────────
>
";

fn menu(selected: usize) -> String {
    let options = [
        "Continue this session as work@example.com",
        "Continue, and don't ask again for sessions started as spare@example.com",
        "Exit Claude Code",
    ];
    let mut s = String::from(
        "This session was started as spare@example.com.\nUsing         work@example.com\n\n",
    );
    for (i, o) in options.iter().enumerate() {
        let cursor = if i == selected { "❯" } else { " " };
        s.push_str(&format!("│ {cursor} {}. {o}\n", i + 1));
    }
    s
}

const CONFIRM: &str = "\
Continue this session as work@example.com?
From then on, this conversation's loops and scheduled tasks can run, and remote
control, if it's on, can upload the history, even if you type nothing.

❯ Continue
  Go back
";

const RUNNING: &str = "\
> continue
● Working on the parser (esc to interrupt)
";

/// A turn running with Claude Code's input box under it, drawn in a pane
/// too narrow for the end of the working line: the spinner, the verb and
/// the timer show, `esc to interrupt` does not. A tip hangs under the
/// working line. `{frame}` is the spinner glyph of the frame.
const SPINNER_CUT: &str = "\
> refactor the parser
● Reading the parser module.
{frame} Cogitating… (12s · ↑ 3.1k tok
  ⎿  Tip: press shift+tab to cycle modes

────────────────────────────────────────
>
────────────────────────────────────────
  ? for shortcuts
";

/// A session idle at its prompt after a finished turn.
const IDLE: &str = "\
> refactor the parser
● Done: the parser now reads nested lists.
────────────────────────────────────────
>
";

// ── Stand-ins ───────────────────────────────────────────────────────────────

#[derive(Default)]
struct MemGuard {
    events: HashSet<String>,
    resumes: Vec<(String, i64)>,
    prompted: Option<i64>,
    deferred: Option<i64>,
    released: u32,
    waiters: HashMap<String, [i64; 2]>,
    /// `claim_waiter` calls.
    claims: u32,
}

impl GuardStore for MemGuard {
    fn seen(&mut self, event: &str) -> io::Result<bool> {
        Ok(self.events.contains(event))
    }
    fn resumes(&mut self, _: &str, _: i64) -> io::Result<Resumes> {
        Ok(Resumes::default())
    }
    fn last_resume(&mut self, session: &str) -> io::Result<Option<i64>> {
        Ok(self
            .resumes
            .iter()
            .filter(|(s, _)| s == session)
            .map(|(_, t)| *t)
            .max())
    }
    fn prepare(&mut self, _: i64) -> io::Result<()> {
        Ok(())
    }
    fn prompted_at(&mut self, _: &str) -> io::Result<Option<i64>> {
        Ok(self.prompted)
    }
    fn defer_move(&mut self, _: &str, swapped_at: i64) -> io::Result<()> {
        self.deferred = Some(swapped_at);
        Ok(())
    }
    fn take_deferred_move(&mut self, _: &str) -> io::Result<Option<i64>> {
        Ok(self.deferred.take())
    }
    fn claim_waiter(&mut self, session: &str, waiter: [i64; 2]) -> io::Result<()> {
        self.claims += 1;
        self.waiters.insert(session.to_string(), waiter);
        Ok(())
    }
    fn waiter(&mut self, session: &str) -> io::Result<Option<[i64; 2]>> {
        Ok(self.waiters.get(session).copied())
    }
    fn commit(
        &mut self,
        event: &str,
        session: &str,
        start: i64,
        now: i64,
    ) -> Result<(), CommitError> {
        if self.events.contains(event) || self.last_resume(session)?.is_some_and(|t| t > start) {
            return Err(CommitError::Duplicate);
        }
        self.events.insert(event.to_string());
        self.resumes.push((session.to_string(), now));
        Ok(())
    }
    fn release(&mut self, event: &str, session: &str, now: i64) -> io::Result<()> {
        self.events.remove(event);
        self.resumes.retain(|(s, t)| !(s == session && *t == now));
        self.released += 1;
        Ok(())
    }
}

struct Fake {
    now: i64,
    guard: MemGuard,
    cycle: Option<CycleStatus>,
    swap: Option<SwapRecord>,
    /// Records the rotator writes, one per `Swap` event.
    swaps: VecDeque<SwapRecord>,
    events: VecDeque<Event>,
    screens: VecDeque<String>,
    pane: PaneCheck,
    keys: Vec<Key>,
    lines: Vec<(Outcome, Option<String>)>,
    /// The `keys-sent` lines a walk writes between its steps, as
    /// (`keys_sent`, `detail`), kept apart from the run's other lines.
    sent: Vec<(Option<u8>, Option<String>)>,
    captures: u32,
    /// When set, the next `Superseded` event is raised by a second hook
    /// run for the same session, started from a `Stop` with no prompt
    /// before it, whose log lines are kept here.
    second_stop: Option<Vec<(Outcome, Option<String>)>>,
    /// When set, a newer hook claims the session as this one arms.
    rival_at_arm: bool,
    /// What `inotify_free` reports.
    inotify_free: Option<u64>,
    /// Whether the hook armed its watches.
    armed: bool,
    /// What `session_interactive` reports (issue #3791).
    interactive: bool,
    /// `arm` calls.
    arms: u32,
    /// `wait_event` calls.
    waits: u32,
    /// `read_swap` calls.
    swap_reads: u32,
    /// Whether the hook watches the pane's draws; when it does and no
    /// scripted event is left, each wait ends with the pane's next draw.
    watching: bool,
    /// Whether `watch_pane` succeeds.
    can_watch: bool,
    /// `unwatch_pane` calls.
    unwatched: u32,
    /// When set, the next `Prompted` event comes with a prompt marker
    /// written at this time.
    next_prompt: Option<i64>,
    /// When set, the `Prompted` event after that comes with a marker
    /// written at this time.
    second_prompt: Option<i64>,
    /// What `auto_switch_on` reports.
    auto_switch: bool,
    /// When set, auto-switch is turned off with the next `Prompted` event.
    off_at_prompt: bool,
    /// When set, a newer hook takes the deferred move with the next
    /// `Prompted` event.
    guard_take_at_prompt: bool,
    /// Draws a watched pane has made with no scripted event left. Past
    /// [`IDLE_DRAWS`] the stand-in's wait reaches its deadline, so a hook
    /// that reads no more draws still ends.
    idle_draws: usize,
    /// When set, the next `Superseded` event comes from a copy to a new
    /// conversation id, which moves this session's waiter name to that id.
    copy_at_superseded: bool,
    /// When set, a watched pane with no scripted event left draws again
    /// only after keys were sent since the last wait: nothing else on
    /// screen changes, so no draw comes by itself.
    quiet_until_keys: bool,
    /// Keys sent at the last `wait_event` call.
    keys_at_last_wait: usize,
}

/// More draws than any budget of one hook reads.
const IDLE_DRAWS: usize = 4 * MAX_DRAWS;

impl Fake {
    fn new(record: Option<SwapRecord>) -> Self {
        Self {
            now: START,
            guard: MemGuard {
                prompted: Some(START - 300),
                ..MemGuard::default()
            },
            // A quiet cycle after the move: the rotator rewrites the last
            // cycle every interval, so by the time a hook reads it the
            // cycle that made the move is usually gone.
            cycle: Some(cycle("stayed", "work")),
            swap: record,
            swaps: VecDeque::new(),
            events: VecDeque::new(),
            screens: VecDeque::new(),
            pane: PaneCheck::Ready {
                pane: Pane::parse(Some(TMUX), Some("%7")).unwrap(),
                holder: HOLDER,
            },
            keys: Vec::new(),
            lines: Vec::new(),
            sent: Vec::new(),
            captures: 0,
            second_stop: None,
            rival_at_arm: false,
            inotify_free: Some(128),
            armed: false,
            interactive: true,
            arms: 0,
            waits: 0,
            swap_reads: 0,
            watching: false,
            can_watch: true,
            unwatched: 0,
            next_prompt: None,
            second_prompt: None,
            auto_switch: true,
            off_at_prompt: false,
            guard_take_at_prompt: false,
            idle_draws: 0,
            copy_at_superseded: false,
            quiet_until_keys: false,
            keys_at_last_wait: 0,
        }
    }
    fn screens(mut self, s: &[&str]) -> Self {
        self.screens = s.iter().map(|s| s.to_string()).collect();
        self
    }
    fn events(mut self, e: &[Event]) -> Self {
        self.events = e.iter().copied().collect();
        self
    }
    fn outcomes(&self) -> Vec<Outcome> {
        self.lines.iter().map(|(o, _)| *o).collect()
    }
}

impl Deps for Fake {
    fn auto_switch_on(&mut self) -> bool {
        self.auto_switch
    }
    fn now(&mut self) -> i64 {
        self.now
    }
    fn read_cycle(&mut self, _: i64) -> Option<CycleStatus> {
        self.cycle.clone()
    }
    fn guard(&mut self) -> &mut dyn GuardStore {
        &mut self.guard
    }
    fn log(&mut self, _: i64, e: &LogEntry) -> Result<(), LogWriteFailure> {
        if e.outcome == Outcome::KeysSent {
            self.sent.push((e.keys_sent, e.detail.clone()));
        } else {
            self.lines.push((e.outcome, e.detail.clone()));
        }
        Ok(())
    }
    fn log_existing(&mut self, now: i64, e: &LogEntry) -> Result<(), LogWriteFailure> {
        self.log(now, e)
    }
    fn rotator_down(&mut self, _: i64) -> bool {
        false
    }
    fn arm(&mut self) -> io::Result<()> {
        self.arms += 1;
        self.armed = true;
        if self.rival_at_arm {
            let session = session_key(SESSION_ID);
            self.guard.waiters.insert(session, [1, self.now + 1]);
        }
        Ok(())
    }
    fn inotify_free(&mut self) -> Option<u64> {
        self.inotify_free
    }
    fn session_interactive(&mut self) -> bool {
        self.interactive
    }
    fn wait_event(&mut self, _: i64) -> Event {
        self.waits += 1;
        self.now += 60;
        // A watched pane draws again after keys; once the scripted screens
        // run out it draws nothing the hook reads (an empty capture).
        let keyed = self.keys.len() > self.keys_at_last_wait;
        self.keys_at_last_wait = self.keys.len();
        let e = match self.events.pop_front() {
            Some(e) => e,
            None if self.watching
                && self.idle_draws < IDLE_DRAWS
                && (keyed || !self.quiet_until_keys) =>
            {
                self.idle_draws += 1;
                Event::Redrawn
            }
            None => Event::Deadline,
        };
        if e == Event::Superseded && self.second_stop.as_ref().is_some_and(Vec::is_empty) {
            // The turn after this hook's own was started without a typed
            // prompt, so no prompt marker was written; its `Stop` starts a
            // second hook on the same guard state. It finds no move and
            // waits until its deadline, which the stand-in reaches at once.
            let mut second = Fake::new(None);
            second.now = self.now;
            second.guard = std::mem::take(&mut self.guard);
            run(&mut second);
            self.guard = std::mem::take(&mut second.guard);
            self.second_stop = Some(second.lines);
        }
        if e == Event::Superseded && std::mem::take(&mut self.copy_at_superseded) {
            let old = session_key(SESSION_ID);
            if let Some(w) = self.guard.waiters.remove(&old) {
                self.guard.waiters.insert(session_key("copied-session"), w);
            }
        }
        if e == Event::Prompted && std::mem::take(&mut self.off_at_prompt) {
            self.auto_switch = false;
        }
        if e == Event::Prompted && std::mem::take(&mut self.guard_take_at_prompt) {
            self.guard.deferred = None;
        }
        if e == Event::Prompted
            && let Some(t) = self.next_prompt.take()
        {
            self.guard.prompted = Some(t);
            self.next_prompt = self.second_prompt.take();
        }
        if e == Event::Swap
            && let Some(r) = self.swaps.pop_front()
        {
            self.swap = Some(r);
        }
        e
    }
    fn read_swap(&mut self, _: i64) -> Option<SwapRecord> {
        self.swap_reads += 1;
        self.swap.clone()
    }
    fn stop_time(&mut self, _: Option<&Path>, _: i64) -> Option<i64> {
        None
    }
    fn pane_check(&mut self) -> PaneCheck {
        self.pane.clone()
    }
    fn screen_check(&mut self, _: &Pane) -> ScreenCheck {
        panic!("the move path never takes the limit path's screen check")
    }
    fn prompt_screen(&mut self, _: &Pane) -> PromptScreen {
        panic!("the move path never weighs a prompt by the limit path's screen")
    }
    fn send_keys(&mut self, _: &Pane, key: Key) -> io::Result<()> {
        self.keys.push(key);
        Ok(())
    }
    fn session_alive_now(&mut self, holder: u32) -> bool {
        holder == HOLDER
    }
    fn move_screen(&mut self, _: &Pane) -> MoveScreen {
        self.captures += 1;
        classify(self.screens.pop_front().unwrap_or_default().as_bytes())
    }
    fn watch_pane(&mut self, _: &Pane) -> io::Result<()> {
        if !self.can_watch {
            return Err(io::Error::from(io::ErrorKind::AlreadyExists));
        }
        self.watching = true;
        Ok(())
    }
    fn unwatch_pane(&mut self) {
        self.unwatched += 1;
        self.watching = false;
    }
    fn copy_link(&mut self, _: Option<&Pane>) -> Option<String> {
        copy_link(Some(TMUX), Some("%7"))
    }
    fn lineage(&mut self) -> Vec<[u64; 2]> {
        vec![[u64::from(HOLDER), 1]]
    }
}

fn cycle(outcome: &str, live: &str) -> CycleStatus {
    CycleStatus {
        at: Some(START - 100),
        measured_at: Some(START - 130),
        outcome: Some(outcome.into()),
        alert: false,
        live: Some(live.into()),
        overflow: None,
        platform_live: false,
        live_room: None,
    }
}

/// A rotator move from `spare` to `work`, between plan logins, made `ago`
/// seconds before START.
fn moved(seq: u64, ago: i64) -> SwapRecord {
    SwapRecord {
        from_org: None,
        to_org: None,
        affinity: None,
        seq,
        live_login: "work".into(),
        from_login: "spare".into(),
        swapped_at: START - ago,
        reading: SwapReading {
            session: 10,
            week: 30,
            measured_at: START - ago - 30,
        },
        overflow: None,
        no_room_models: Vec::new(),
        rotator_plan_move: true,
        rotator_credit_move: false,
    }
}

fn stop_payload() -> Vec<u8> {
    serde_json::json!({
        "hook_event_name": "Stop",
        "session_id": SESSION_ID,
        "transcript_path": "/nonexistent/transcript.jsonl",
        "stop_hook_active": false,
    })
    .to_string()
    .into_bytes()
}

/// Runs the hook as the binary does and returns its exit code and stderr.
fn run(d: &mut Fake) -> (i32, String) {
    let mut err = Vec::new();
    let code = run_with_io(&stop_payload()[..], &mut err, d);
    (code, String::from_utf8(err).unwrap())
}

// ── Screens ─────────────────────────────────────────────────────────────────

#[test]
fn screens_are_matched_by_text() {
    assert_eq!(classify(NOTHING_SENT.as_bytes()), MoveScreen::NothingSent);
    // The option above `don't ask again` is none the menu offers, so a
    // cursor there proves nothing; `Exit Claude Code` is one line below.
    let on = |cursor| MoveScreen::Menu {
        cursor,
        target: 0,
        choice: Choice::DontAskAgain,
    };
    assert_eq!(classify(menu(1).as_bytes()), on(0));
    assert_eq!(
        classify(menu(0).as_bytes()),
        MoveScreen::MenuSelectionUnproven
    );
    assert_eq!(classify(menu(2).as_bytes()), on(1));
    assert_eq!(
        classify(CONFIRM.as_bytes()),
        MoveScreen::Confirm {
            on_continue: true,
            form: Some(Choice::DontAskAgain)
        }
    );
    assert_eq!(
        classify(IDLE.as_bytes()),
        MoveScreen::Unrecognised(AT_PROMPT)
    );
    assert_eq!(
        classify(RUNNING.as_bytes()),
        MoveScreen::Unrecognised(TURN_RUNNING)
    );
    assert!(matches!(classify(b"   \n"), MoveScreen::Unrecognised(_)));
}

#[test]
fn a_menu_with_no_single_cursor_line_is_unproven() {
    let none = menu(9);
    assert_eq!(classify(none.as_bytes()), MoveScreen::MenuSelectionUnproven);
    let two = menu(1).replace("  3. Exit", "❯ 3. Exit");
    assert_eq!(classify(two.as_bytes()), MoveScreen::MenuSelectionUnproven);
}

#[test]
fn a_refusal_above_a_later_turn_is_not_answered() {
    let screen = format!("{NOTHING_SENT}> continue\n● Done.\n");
    assert!(matches!(
        classify(screen.as_bytes()),
        MoveScreen::Unrecognised(_)
    ));
}

// ── The move path ───────────────────────────────────────────────────────────

/// Issue #3850: Enter on the selected `don't ask again` brings up the
/// confirmation screen; after the pane draws it, Enter on `Continue`. A
/// prompt marker written meanwhile does not end the walk.
#[test]
fn dont_ask_again_selected_gets_enter_and_then_the_confirmation_gets_enter() {
    let menu = menu(1);
    let mut d = Fake::new(Some(moved(4, 120)))
        .screens(&[&menu, CONFIRM])
        .events(&[Event::Prompted, Event::Redrawn]);
    let (code, err) = run(&mut d);
    assert_eq!((code, err.as_str()), (0, ""));
    assert_eq!(d.keys, vec![Key::Enter, Key::Enter]);
    assert_eq!(
        d.lines,
        vec![(Outcome::ResumedKeys, Some(CONFIRM_ANSWERED.to_string()))]
    );
    assert_eq!(d.captures, 2);
    assert_eq!(d.unwatched, 1, "the pane watch ends with the hook");
}

/// Enter is never sent while the cursor is on `Exit Claude Code` or on a
/// line the menu does not offer: the cursor moves up first, and Enter
/// follows only after a later draw shows it on `don't ask again`.
#[test]
fn exit_claude_code_selected_never_gets_enter() {
    let mut unproven = Fake::new(Some(moved(4, 120))).screens(&[&menu(0)]);
    run(&mut unproven);
    assert!(unproven.keys.is_empty());
    assert_eq!(
        unproven.lines,
        vec![(
            Outcome::ScreenUnrecognised,
            Some(SELECTION_UNPROVEN.to_string())
        )]
    );

    // The second capture still shows the cursor on Exit: the Up is on its
    // way. No second Up is added to it, and no Enter follows; the pane
    // then draws nothing the hook reads, and the walk ends after
    // MAX_DRAWS draws with the menu left for a person.
    let mut on_exit = Fake::new(Some(moved(4, 120))).screens(&[&menu(2), &menu(2)]);
    run(&mut on_exit);
    assert!(!on_exit.keys.contains(&Key::Enter));
    assert_eq!(on_exit.keys, vec![Key::Up]);
    assert_eq!(
        on_exit.lines,
        vec![(
            Outcome::ScreenUnrecognised,
            Some(SELECTION_UNPROVEN.to_string())
        )]
    );
    assert_eq!(on_exit.captures as usize, 1 + MAX_DRAWS);

    let mut moved_up = Fake::new(Some(moved(4, 120))).screens(&[&menu(2), &menu(1), CONFIRM]);
    run(&mut moved_up);
    assert_eq!(moved_up.keys, vec![Key::Up, Key::Enter, Key::Enter]);
    assert_eq!(moved_up.outcomes(), vec![Outcome::ResumedKeys]);
}

/// A confirmation screen with its cursor on `Go Back` gets Up, and Enter
/// only once a later draw shows the cursor on `Continue`.
#[test]
fn the_confirm_screen_gets_enter_only_on_continue() {
    let back = CONFIRM
        .replace("❯ Continue", "  Continue")
        .replace("  Go back", "❯ Go back");
    // The second `back` is a capture taken before the Up landed: it gets
    // no second Up.
    let mut d = Fake::new(Some(moved(4, 120))).screens(&[&back, &back, CONFIRM]);
    run(&mut d);
    assert_eq!(d.keys, vec![Key::Up, Key::Enter]);
    assert_eq!(
        d.lines,
        vec![(Outcome::ResumedKeys, Some(CONFIRM_ANSWERED.to_string()))]
    );

    // A pane whose draws cannot be waited on keeps the screen for a person.
    let mut unwatched = Fake::new(Some(moved(4, 120))).screens(&[&back]);
    unwatched.can_watch = false;
    run(&mut unwatched);
    assert!(unwatched.keys.is_empty());
    assert_eq!(
        unwatched.lines,
        vec![(
            Outcome::ScreenUnrecognised,
            Some(CONFIRM_UNPROVEN.to_string())
        )]
    );
}

#[test]
fn a_hand_switch_or_an_overflow_move_gets_no_keys() {
    let menu = menu(1);
    // A `profile switch` writes a record without `rotator_plan_move`, and
    // so does a rotator move from an overflow or API-key login.
    let mut switched = Fake::new(Some(SwapRecord {
        rotator_plan_move: false,
        ..moved(4, 120)
    }))
    .screens(&[&menu]);
    switched.cycle = Some(cycle("switched", "work"));
    let mut off_overflow = Fake::new(Some(SwapRecord {
        rotator_plan_move: false,
        ..moved(4, 120)
    }))
    .screens(&[&menu]);
    off_overflow.cycle.as_mut().unwrap().overflow = Some("out".into());
    let mut overflow_record = Fake::new(Some(SwapRecord {
        overflow: Some(OverflowTarget {
            tier: 1,
            spend_block: false,
        }),
        ..moved(4, 120)
    }))
    .screens(&[&menu]);
    // The ledger now shows the record's login on overflow.
    let mut overflow_cycle = Fake::new(Some(moved(4, 120))).screens(&[&menu]);
    overflow_cycle.cycle.as_mut().unwrap().overflow = Some("on".into());
    let mut platform = Fake::new(Some(moved(4, 120))).screens(&[&menu]);
    platform.cycle.as_mut().unwrap().platform_live = true;
    for d in [
        &mut switched,
        &mut off_overflow,
        &mut overflow_record,
        &mut overflow_cycle,
        &mut platform,
    ] {
        let (code, _) = run(d);
        assert_eq!(code, 0);
        assert!(d.keys.is_empty());
        assert_eq!(
            d.captures, 0,
            "the pane is not read for a move that does not qualify"
        );
        assert_eq!(d.outcomes(), vec![Outcome::NoCapacityTimeout]);
    }
}

/// The refused turn ends after the rotator has recorded later, quiet
/// cycles: the move is still the rotator's, so it is answered.
#[test]
fn a_move_is_answered_after_later_quiet_cycles() {
    for later in ["stayed", "stayed-unread", "held", "alerted"] {
        let mut d = Fake::new(Some(moved(4, 1300))).screens(&[NOTHING_SENT]);
        d.guard.prompted = Some(START - 1400);
        d.cycle = Some(cycle(later, "work"));
        run(&mut d);
        assert_eq!(d.keys, RESUME_KEYS.to_vec(), "after a {later} cycle");
        assert_eq!(d.outcomes(), vec![Outcome::ResumedKeys]);
    }
}

#[test]
fn a_move_from_before_the_turn_gets_no_keys() {
    // The session's last prompt came after the move.
    let menu = menu(1);
    let mut d = Fake::new(Some(moved(4, 900))).screens(&[&menu]);
    run(&mut d);
    assert!(d.keys.is_empty());
    assert_eq!(d.captures, 0);
}

#[test]
fn a_move_written_while_the_hook_waits_is_acted_on() {
    let mut d = Fake::new(None)
        .screens(&[NOTHING_SENT])
        .events(&[Event::Swap]);
    d.swaps.push_back(SwapRecord {
        swapped_at: START + 30,
        ..moved(5, 0)
    });
    run(&mut d);
    assert_eq!(d.keys, RESUME_KEYS.to_vec());
}

#[test]
fn an_unreadable_screen_gets_zero_keys_and_a_detail() {
    let mut d = Fake::new(Some(moved(4, 120))).screens(&[""]);
    let (code, err) = run(&mut d);
    assert_eq!((code, err.as_str()), (0, ""));
    assert!(d.keys.is_empty());
    assert_eq!(
        d.lines,
        vec![(
            Outcome::ScreenUnrecognised,
            Some(SCREEN_UNREADABLE.to_string())
        )]
    );
    assert_eq!(d.guard.deferred, None);
}

#[test]
fn a_screen_with_no_move_screen_gets_zero_keys_and_defers_the_move() {
    for screen in ["$ ls\nREADME.md\n", RUNNING, IDLE] {
        let mut d = Fake::new(Some(moved(4, 120))).screens(&[screen]);
        let (code, err) = run(&mut d);
        assert_eq!((code, err.as_str()), (0, ""));
        assert!(d.keys.is_empty());
        // The hook goes on waiting for the next prompt; the stand-in has
        // none, so it reaches its deadline.
        assert_eq!(
            d.lines,
            vec![
                (Outcome::NotResumed, Some(MOVE_DEFERRED.to_string())),
                (Outcome::NoCapacityTimeout, None)
            ]
        );
        assert_eq!(d.guard.deferred, Some(START - 120));
        assert!(d.guard.events.is_empty(), "a deferral claims nothing");
    }
}

/// The idle-then-refused path: a hook waiting after a finished turn sees
/// the move while the session is idle, defers it, and the hook of the next
/// turn, whose prompt came after the move, answers the refusal.
#[test]
fn a_move_made_while_idle_is_answered_after_the_next_prompt() {
    let mut idle = Fake::new(None).screens(&[IDLE]).events(&[Event::Swap]);
    idle.cycle = Some(cycle("swapped", "work"));
    idle.swaps.push_back(SwapRecord {
        swapped_at: START + 30,
        ..moved(5, 0)
    });
    run(&mut idle);
    assert!(idle.keys.is_empty());
    assert_eq!(
        idle.lines,
        vec![
            (Outcome::NotResumed, Some(MOVE_DEFERRED.to_string())),
            (Outcome::NoCapacityTimeout, None)
        ]
    );
    let record = idle.swap.clone();

    // The next prompt at START + 600 is refused and its turn ends at
    // START + 700, past the rotator's 600-second interval: the ledger's last
    // cycle is now a quiet one (`Fake::new` reads `stayed`).
    let next = |guard: MemGuard| {
        let mut d = Fake::new(record.clone()).screens(&[NOTHING_SENT]);
        d.now = START + 700;
        assert_eq!(d.cycle.as_ref().unwrap().outcome.as_deref(), Some("stayed"));
        d.guard = MemGuard {
            prompted: Some(START + 600),
            ..guard
        };
        d
    };
    let mut refused = next(std::mem::take(&mut idle.guard));
    run(&mut refused);
    assert_eq!(refused.keys, RESUME_KEYS.to_vec());
    assert_eq!(refused.outcomes(), vec![Outcome::ResumedKeys]);
    assert_eq!(refused.guard.deferred, None);

    // Without the deferral the same turn's hook never sees the move.
    let mut unaware = next(MemGuard::default());
    run(&mut unaware);
    assert!(unaware.keys.is_empty());
    assert_eq!(unaware.captures, 0);
}

/// A deferred move is offered to one hook: when that turn shows none of the
/// move screens either, it is logged once and not deferred again.
#[test]
fn a_deferred_move_is_not_deferred_again() {
    let mut d = Fake::new(Some(moved(4, 900))).screens(&[IDLE]);
    d.guard.deferred = Some(START - 900);
    run(&mut d);
    assert!(d.keys.is_empty());
    assert_eq!(
        d.lines,
        vec![(Outcome::ScreenUnrecognised, Some(AT_PROMPT.to_string()))]
    );
    assert_eq!(d.guard.deferred, None);
}

/// A deferral taken by a hook whose first read finds the move no longer
/// qualifies (another login is live now) is not dropped without a word: one
/// `not-resumed` line says so, and the hook then waits as for any turn.
#[test]
fn a_deferral_that_no_longer_qualifies_is_logged_as_dropped() {
    let mut d = Fake::new(Some(moved(4, 900))).screens(&[NOTHING_SENT]);
    d.guard.deferred = Some(START - 900);
    d.cycle = Some(cycle("stayed", "spare"));
    let (code, err) = run(&mut d);
    assert_eq!((code, err.as_str()), (0, ""));
    assert!(d.keys.is_empty());
    assert_eq!(d.captures, 0);
    assert_eq!(
        d.lines,
        vec![
            (Outcome::NotResumed, Some(DEFERRAL_DROPPED.to_string())),
            (Outcome::NoCapacityTimeout, None),
        ]
    );
    assert_eq!(d.guard.deferred, None);

    // With no deferral the same wait writes only its own end.
    let mut plain = Fake::new(Some(moved(4, 900))).screens(&[NOTHING_SENT]);
    plain.cycle = Some(cycle("stayed", "spare"));
    run(&mut plain);
    assert_eq!(plain.outcomes(), vec![Outcome::NoCapacityTimeout]);
}

#[test]
fn nothing_was_sent_with_a_qualifying_move_resumes_once() {
    let mut d = Fake::new(Some(moved(4, 120))).screens(&[NOTHING_SENT]);
    run(&mut d);
    assert_eq!(d.keys, RESUME_KEYS.to_vec());
    assert_eq!(d.outcomes(), vec![Outcome::ResumedKeys]);

    // The same move delivered again is older than the session's last
    // resume, so it no longer qualifies: no capture and no more keys.
    let guard = std::mem::take(&mut d.guard);
    let mut again = Fake::new(Some(moved(4, 120))).screens(&[NOTHING_SENT]);
    again.guard = MemGuard {
        prompted: Some(START - 300),
        ..guard
    };
    run(&mut again);
    assert!(again.keys.is_empty());
    assert_eq!(again.captures, 0);
    assert_eq!(again.guard.resumes.len(), 1);
}

#[test]
fn the_move_path_writes_no_limit_accounting_and_never_exits_2() {
    let mut d = Fake::new(Some(moved(4, 120))).screens(&[NOTHING_SENT]);
    run(&mut d);
    let session = session_key(SESSION_ID);
    let key = move_event_key(SESSION_ID, 4, "work", START - 120);
    assert_eq!(d.guard.events, HashSet::from([key.clone()]));
    // The marker is in the move domain: no limit event key for the session
    // can name it.
    for live in [None, Some("work"), Some("spare")] {
        assert_ne!(
            event_key(SESSION_ID, Some("rate_limit"), None, None, live),
            key
        );
    }
    assert_eq!(d.guard.resumes.len(), 1);
    assert_eq!(d.guard.resumes[0].0, session);

    // Every refusal exits 0 with nothing on stderr.
    let menu = menu(0);
    for (pane, screen) in [
        (PaneCheck::None, NOTHING_SENT),
        (PaneCheck::Unverified("tty-mismatch"), NOTHING_SENT),
        (d.pane.clone(), menu.as_str()),
        (d.pane.clone(), "unknown"),
    ] {
        let mut f = Fake::new(Some(moved(4, 120))).screens(&[screen]);
        f.pane = pane;
        let (code, err) = run(&mut f);
        assert_eq!((code, err.as_str()), (0, ""));
        assert!(f.keys.is_empty());
        assert!(f.guard.events.is_empty());
    }
}

#[test]
fn a_failed_first_key_releases_the_claim() {
    let mut d = Fake::new(Some(moved(4, 120))).screens(&[NOTHING_SENT]);
    d.pane = PaneCheck::Ready {
        pane: Pane::parse(Some(TMUX), Some("%7")).unwrap(),
        holder: HOLDER + 1,
    };
    let (code, _) = run(&mut d);
    assert_eq!(code, 0);
    assert!(d.keys.is_empty());
    assert_eq!(d.guard.released, 1);
    assert!(d.guard.events.is_empty());
    assert_eq!(d.outcomes(), vec![Outcome::ResumeKeysFailed]);
}

#[test]
fn qualifies_needs_a_rotator_plan_move_onto_the_live_login() {
    let r = moved(4, 120);
    let c = cycle("stayed", "work");
    assert!(qualifies(&r, Some(&c), START - 300, None, START));
    for later in ["swapped", "stayed-unread", "held", "alerted"] {
        assert!(
            qualifies(&r, Some(&cycle(later, "work")), START - 300, None, START),
            "the last cycle's outcome ({later}) does not decide"
        );
    }
    assert!(!qualifies(&r, None, START - 300, None, START));
    assert!(
        !qualifies(
            &r,
            Some(&cycle("stayed", "spare")),
            START - 300,
            None,
            START
        ),
        "the record's login is no longer live"
    );
    let hand = SwapRecord {
        rotator_plan_move: false,
        ..r.clone()
    };
    assert!(
        !qualifies(&hand, Some(&c), START - 300, None, START),
        "a hand switch, or a move off an overflow or API-key login"
    );
    assert!(
        !qualifies(&r, Some(&c), START - 60, None, START),
        "before the turn"
    );
    assert!(
        !qualifies(&r, Some(&c), START - 300, Some(START - 120), START),
        "already resumed"
    );
    assert!(
        !qualifies(&r, Some(&c), START - 300, None, START - 200),
        "in the future"
    );
    let same = SwapRecord {
        from_login: "work".into(),
        ..r
    };
    assert!(!qualifies(&same, Some(&c), START - 300, None, START));
}

/// Issue #3867: a move onto the rotator's credit fallback for want of plan
/// room is a move between plan logins, recorded with the fallback's
/// overflow tier; a move onto a marked overflow profile is not.
#[test]
fn qualifies_takes_a_move_onto_the_credit_fallback_but_not_onto_overflow() {
    use amplihack_utils::rotator_status::swap_record::CREDIT_FALLBACK_TIER;
    let c = cycle("stayed", "work");
    let onto = |tier| SwapRecord {
        overflow: Some(OverflowTarget {
            tier,
            spend_block: false,
        }),
        ..moved(4, 120)
    };
    let fallback = onto(CREDIT_FALLBACK_TIER);
    assert!(fallback.has_room());
    assert!(qualifies(&fallback, Some(&c), START - 300, None, START));
    assert!(!qualifies(&onto(2), Some(&c), START - 300, None, START));
}

// ── One waiting hook per session ────────────────────────────────────────────

#[test]
fn a_second_stop_with_no_prompt_supersedes_the_waiting_hook() {
    // The first hook finds no move and waits. The session's next turn is
    // started by an `asyncRewake` wake, not a typed prompt, so no prompt
    // marker ends the first hook; the second turn's `Stop` names a newer
    // waiter, and the first hook ends on that event.
    let mut d = Fake::new(None).events(&[Event::Superseded]);
    d.second_stop = Some(Vec::new());
    let (code, err) = run(&mut d);
    assert_eq!((code, err.as_str()), (0, ""));
    assert_eq!(
        d.lines,
        vec![(Outcome::MovedOn, Some(SUPERSEDED.to_string()))]
    );
    // The second hook ran its whole wait and was not itself superseded.
    let second = d.second_stop.unwrap();
    assert_eq!(second, vec![(Outcome::NoCapacityTimeout, None)]);
    // The marker names the second hook, whose start is later.
    let waiter = d.guard.waiters.get(&session_key(SESSION_ID)).copied();
    assert_eq!(waiter.map(|[_, start]| start), Some(START + 60));
    assert!(d.keys.is_empty());
}

#[test]
fn a_waiter_marker_naming_this_hook_does_not_end_the_wait() {
    // Another session's marker raises the same event; this session's
    // marker still names this hook, so the wait goes on to the move.
    let mut d = Fake::new(None)
        .screens(&[NOTHING_SENT])
        .events(&[Event::Superseded, Event::Swap]);
    d.swaps.push_back(moved(4, -90));
    run(&mut d);
    assert_eq!(d.keys, RESUME_KEYS.to_vec());
    assert_eq!(d.outcomes(), vec![Outcome::ResumedKeys]);
}

#[test]
fn a_hook_already_replaced_before_it_waits_ends_at_once() {
    // A newer hook claimed the session between this hook's claim and its
    // watch, so no event shows it; the hook reads the marker once after
    // arming and ends before it reads the swap record.
    let mut d = Fake::new(Some(moved(4, 120))).screens(&[NOTHING_SENT]);
    d.rival_at_arm = true;
    run(&mut d);
    assert!(d.keys.is_empty());
    assert_eq!(d.captures, 0);
    assert_eq!(
        d.lines,
        vec![(Outcome::MovedOn, Some(SUPERSEDED.to_string()))]
    );
}

// ── Inotify room across the host ────────────────────────────────────────────

#[test]
fn a_hook_with_no_more_than_the_reserve_free_does_not_arm() {
    let session = session_key(SESSION_ID);
    for free in [0, INOTIFY_RESERVE] {
        let mut d = Fake::new(Some(moved(4, 120))).screens(&[NOTHING_SENT]);
        d.inotify_free = Some(free);
        // An older hook is waiting for the session.
        d.guard.waiters.insert(session.clone(), [1, START - 600]);
        let (code, err) = run(&mut d);
        assert_eq!((code, err.as_str()), (0, ""));
        assert!(!d.armed, "{free} free: no watch is set up");
        assert!(d.keys.is_empty());
        assert_eq!(d.captures, 0);
        assert_eq!(
            d.lines,
            vec![(Outcome::WatchLost, Some(INOTIFY_LOW.to_string()))]
        );
        assert_eq!(
            d.guard.waiters.get(&session),
            Some(&[1, START - 600]),
            "the older waiter is left in place"
        );
    }
}

#[test]
fn a_hook_that_cannot_count_free_instances_does_not_arm() {
    let mut d = Fake::new(Some(moved(4, 120))).screens(&[NOTHING_SENT]);
    d.inotify_free = None;
    run(&mut d);
    assert!(!d.armed);
    assert!(d.keys.is_empty());
    assert_eq!(
        d.lines,
        vec![(Outcome::WatchLost, Some(INOTIFY_UNKNOWN.to_string()))]
    );
}

#[test]
fn a_hook_with_more_than_the_reserve_free_arms_and_answers() {
    let mut d = Fake::new(Some(moved(4, 120))).screens(&[NOTHING_SENT]);
    d.inotify_free = Some(INOTIFY_RESERVE + 1);
    run(&mut d);
    assert!(d.armed);
    assert_eq!(d.keys, RESUME_KEYS.to_vec());
    assert_eq!(d.outcomes(), vec![Outcome::ResumedKeys]);
}

// ── Print-mode sessions (issue #3791) ───────────────────────────────────────

/// A `Stop` from a session that is not interactive, with auto-switch on, the
/// rotator running and a qualifying move on record.
fn not_interactive_stop() -> Fake {
    let mut d = Fake::new(Some(moved(4, 120))).screens(&[NOTHING_SENT]);
    d.interactive = false;
    run(&mut d);
    d
}

fn assert_ended_at_once(d: &Fake) {
    assert_eq!(d.guard.claims, 0, "no waiter claimed");
    assert!(d.guard.waiters.is_empty(), "no waiter recorded");
    assert_eq!(d.arms, 0, "no watch armed");
    assert_eq!(d.waits, 0, "no wait");
    assert_eq!(d.swap_reads, 0, "no swap record read");
    assert!(d.keys.is_empty());
    assert_eq!(
        d.lines,
        vec![(Outcome::WatchLost, Some(NOT_INTERACTIVE.to_string()))]
    );
}

#[test]
fn a_print_mode_stop_ends_at_once_without_claiming_or_arming() {
    let d = not_interactive_stop();
    assert_ended_at_once(&d);
}

#[test]
fn an_interactive_stop_claims_arms_and_waits_as_before() {
    let mut d = Fake::new(None).events(&[Event::Deadline]);
    let (code, _) = run(&mut d);
    assert_eq!(code, 0);
    assert_eq!(d.guard.claims, 1, "one waiter claimed");
    assert_eq!(d.arms, 1, "one watch armed");
    assert_eq!(d.waits, 1, "the stand-in event ends the wait");
    assert!(
        !d.lines
            .iter()
            .any(|(_, detail)| detail.as_deref() == Some(NOT_INTERACTIVE))
    );
}

// ── Issue #3851: moves to or from a credit login ────────────────────────────

/// A rotator move from `from` to `to` that the rotator recorded as to or
/// from a credit login; `onto_tier` is the tier of the login made live when
/// it is marked for overflow.
fn credit_moved(from: &str, to: &str, onto_tier: Option<u8>) -> SwapRecord {
    SwapRecord {
        live_login: to.into(),
        from_login: from.into(),
        overflow: onto_tier.map(|tier| OverflowTarget {
            tier,
            spend_block: false,
        }),
        rotator_plan_move: false,
        rotator_credit_move: true,
        ..moved(4, 120)
    }
}

/// A stand-in session stopped by `r`, with the ledger showing `r`'s login
/// live (on overflow when `on_overflow`), at `nothing was sent`.
fn stopped_by(r: SwapRecord, on_overflow: bool) -> Fake {
    let live = r.live_login.clone();
    let mut d = Fake::new(Some(r)).screens(&[NOTHING_SENT]);
    d.cycle = Some(cycle("stayed", &live));
    if on_overflow {
        d.cycle.as_mut().unwrap().overflow = Some("on".into());
    }
    d
}

#[test]
fn a_rotator_move_from_a_plan_login_onto_a_credit_login_continues_the_session() {
    let mut d = stopped_by(credit_moved("work", "credits", Some(1)), true);
    run(&mut d);
    assert_eq!(d.keys, RESUME_KEYS.to_vec());
    assert_eq!(d.outcomes(), vec![Outcome::ResumedKeys]);
}

#[test]
fn a_rotator_move_from_a_credit_login_back_to_a_plan_login_continues_the_session() {
    let mut d = stopped_by(credit_moved("credits", "work", None), false);
    run(&mut d);
    assert_eq!(d.keys, RESUME_KEYS.to_vec());
    assert_eq!(d.outcomes(), vec![Outcome::ResumedKeys]);
}

#[test]
fn a_hand_switch_onto_a_credit_login_or_an_api_key_move_gets_no_keys() {
    let hand = SwapRecord {
        rotator_credit_move: false,
        ..credit_moved("work", "credits", Some(1))
    };
    let onto_api_key = credit_moved("work", "api", Some(10));
    let mut api_key_live = stopped_by(credit_moved("work", "credits", Some(1)), true);
    api_key_live.cycle.as_mut().unwrap().platform_live = true;
    let mut cases = [
        stopped_by(hand, true),
        stopped_by(onto_api_key, true),
        api_key_live,
    ];
    for d in &mut cases {
        run(d);
        assert!(d.keys.is_empty(), "{:?}", d.lines);
        assert_eq!(d.captures, 0, "{:?}", d.lines);
    }
}

// ── Issues #3850 and #3852: the menu and confirmation forms ─────────────────
//
// The screens below are built from the strings in the Claude Code release
// binaries, as the pull request describes; none was captured from a live
// session, since no run has reached a refused turn. The account menu's
// options carry no numbers,
// come in a fixed order, and the cursor starts on `Exit Claude Code`. The
// confirmation screen's cursor starts on `Go Back`, and its options are
// drawn dim while they are still disabled.

/// The account menu, with `don't ask again` offered when `dont_ask` is set,
/// and the cursor on option `cursor` (0 is `Exit Claude Code`).
fn account_menu(cursor: usize, dont_ask: bool) -> String {
    let mut options = vec![
        "Exit Claude Code",
        "Change login",
        "Copy to work@example.com and continue",
    ];
    if dont_ask {
        options.push("Continue, and don't ask again for spare@example.com … work@example.com");
    }
    let mut s = String::from(
        "This session belongs to another account\n\
         Started as spare@example.com\n\
         Logged in as work@example.com\n\n",
    );
    for (i, o) in options.iter().enumerate() {
        let c = if i == cursor { "❯" } else { " " };
        s.push_str(&format!(" {c} {o}\n"));
    }
    s
}

/// The confirmation screen after the copy option (`copy`) or after `don't
/// ask again`, with the cursor on `Continue` or `Go Back`, and its options
/// drawn dim, as `capture-pane -e` shows them, when `dim` is set.
fn confirmation(copy: bool, on_continue: bool, dim: bool) -> String {
    let title = if copy {
        "Copy this session to work@example.com?"
    } else {
        "Continue this session as work@example.com?"
    };
    let (cont, back) = if on_continue {
        ("❯ Continue", "  Go Back")
    } else {
        ("  Continue", "❯ Go Back")
    };
    let (on, off) = if dim {
        ("\x1b[2m", "\x1b[0m")
    } else {
        ("", "")
    };
    format!(
        "{title}\n\
         Continuing this conversation in a new account shares its history.\n\n\
         {on}{cont}\n{back}{off}\n"
    )
}

#[test]
fn every_menu_form_names_its_target_and_the_proved_cursor() {
    assert_eq!(
        classify(account_menu(0, true).as_bytes()),
        MoveScreen::Menu {
            cursor: 0,
            target: 3,
            choice: Choice::DontAskAgain
        }
    );
    // #3852: only Exit, Change login and Copy are offered.
    assert_eq!(
        classify(account_menu(1, false).as_bytes()),
        MoveScreen::Menu {
            cursor: 1,
            target: 2,
            choice: Choice::Copy
        }
    );
    // Exit and Change login alone offer nothing to go on with.
    let neither = account_menu(0, false).replace("Copy to", "Move to");
    assert!(matches!(
        classify(neither.as_bytes()),
        MoveScreen::Unrecognised(_)
    ));
}

#[test]
fn every_confirmation_form_is_recognised_and_dim_options_are_not_answered() {
    for copy in [true, false] {
        let form = Some(if copy {
            Choice::Copy
        } else {
            Choice::DontAskAgain
        });
        assert_eq!(
            classify(confirmation(copy, false, false).as_bytes()),
            MoveScreen::Confirm {
                on_continue: false,
                form
            }
        );
        assert_eq!(
            classify(confirmation(copy, true, false).as_bytes()),
            MoveScreen::Confirm {
                on_continue: true,
                form
            }
        );
        assert_eq!(
            classify(confirmation(copy, false, true).as_bytes()),
            MoveScreen::ConfirmUnproven
        );
    }
    // A colour value of 2 is not the dim attribute.
    let coloured =
        confirmation(true, true, false).replace("❯ Continue", "\x1b[38;2;2;2;2m❯ Continue");
    assert_eq!(
        classify(coloured.as_bytes()),
        MoveScreen::Confirm {
            on_continue: true,
            form: Some(Choice::Copy)
        }
    );
    // With the title scrolled away, the copy form's loops sentence still
    // names it; with neither on screen the form is not known.
    let untitled = |copy| {
        confirmation(copy, true, false)
            .lines()
            .skip(1)
            .collect::<Vec<_>>()
            .join("\n")
    };
    let loops = format!(
        "From then on, this conversation's loops and scheduled tasks can run.\n{}",
        untitled(true)
    );
    assert_eq!(
        classify(loops.as_bytes()),
        MoveScreen::Confirm {
            on_continue: true,
            form: Some(Choice::Copy)
        }
    );
    assert_eq!(
        classify(untitled(false).as_bytes()),
        MoveScreen::Confirm {
            on_continue: true,
            form: None
        }
    );
}

/// #3850: the session stopped at `nothing was sent` goes past the menu and
/// the confirmation screen, which the hook stopped at before.
#[test]
fn the_hook_goes_past_the_menu_and_the_confirmation_screen() {
    let screens = [
        NOTHING_SENT.to_string(),
        account_menu(0, true),
        account_menu(1, true),
        account_menu(2, true),
        account_menu(3, true),
        confirmation(false, false, true),
        confirmation(false, false, false),
        confirmation(false, true, false),
    ];
    let screens: Vec<&str> = screens.iter().map(String::as_str).collect();
    let mut d = Fake::new(Some(moved(4, 120))).screens(&screens);
    let (code, err) = run(&mut d);
    assert_eq!((code, err.as_str()), (0, ""));
    let mut want = RESUME_KEYS.to_vec();
    want.extend([
        Key::Down,
        Key::Down,
        Key::Down,
        Key::Enter,
        Key::Up,
        Key::Enter,
    ]);
    assert_eq!(d.keys, want);
    assert_eq!(
        d.lines,
        vec![(Outcome::ResumedKeys, Some(CONFIRM_ANSWERED.to_string()))]
    );
    assert_eq!(d.guard.resumes.len(), 1, "one claim for the whole walk");
}

/// Ruling 1 on review round 1: after the resume keys, a frame that shows
/// none of the move screens (the submitted prompt below the refusal, then
/// an empty capture) waits for the next draw, and the menu that follows is
/// answered. Each step that waits logs the keys sent so far.
#[test]
fn an_unrecognised_frame_after_the_resume_keys_waits_for_the_menu() {
    let submitted = format!("{NOTHING_SENT}\n> continue\n");
    let screens = [
        NOTHING_SENT.to_string(),
        submitted,
        String::new(),
        account_menu(0, true),
        account_menu(1, true),
        account_menu(2, true),
        account_menu(3, true),
        confirmation(false, false, false),
        confirmation(false, true, false),
    ];
    let screens: Vec<&str> = screens.iter().map(String::as_str).collect();
    let mut d = Fake::new(Some(moved(4, 120))).screens(&screens);
    let (code, err) = run(&mut d);
    assert_eq!((code, err.as_str()), (0, ""));
    let mut want = RESUME_KEYS.to_vec();
    want.extend([
        Key::Down,
        Key::Down,
        Key::Down,
        Key::Enter,
        Key::Up,
        Key::Enter,
    ]);
    assert_eq!(d.keys, want);
    assert_eq!(
        d.lines,
        vec![(Outcome::ResumedKeys, Some(CONFIRM_ANSWERED.to_string()))]
    );
    // One line per step that waits for a draw, counting the keys sent so
    // far; the final Enter is in the walk's own line.
    let r = RESUME_KEYS.len() as u8;
    let step = |n: u8, d: &str| (Some(n), Some(d.to_string()));
    assert_eq!(
        d.sent,
        vec![
            (Some(r), None),
            step(r + 1, MENU_MOVED),
            step(r + 2, MENU_MOVED),
            step(r + 3, MENU_MOVED),
            step(r + 4, MENU_ANSWERED),
            step(r + 5, CONFIRM_MOVED),
        ]
    );
}

/// #3852: with only Exit, Change login and Copy offered, the hook chooses
/// Copy and confirms it.
#[test]
fn a_menu_offering_only_copy_is_answered_with_copy() {
    let screens = [
        account_menu(0, false),
        account_menu(1, false),
        account_menu(2, false),
        confirmation(true, false, false),
        confirmation(true, true, false),
    ];
    let screens: Vec<&str> = screens.iter().map(String::as_str).collect();
    let mut d = Fake::new(Some(moved(4, 120))).screens(&screens);
    run(&mut d);
    assert_eq!(
        d.keys,
        vec![Key::Down, Key::Down, Key::Enter, Key::Up, Key::Enter]
    );
    assert_eq!(d.outcomes(), vec![Outcome::ResumedKeys]);
}

/// A screen the hook does not know, after its keys, gets no more keys: it
/// may be a frame caught part-drawn, so the walk waits for a later draw,
/// and when none shows the menu it ends with the menu left for a person.
#[test]
fn an_unknown_screen_in_the_walk_gets_no_keys() {
    let menu = account_menu(0, true);
    let mut d = Fake::new(Some(moved(4, 120))).screens(&[&menu, "$ ls\nREADME.md\n"]);
    run(&mut d);
    assert_eq!(d.keys, vec![Key::Down]);
    assert_eq!(
        d.lines,
        vec![(
            Outcome::ScreenUnrecognised,
            Some(SELECTION_UNPROVEN.to_string())
        )]
    );
}

/// Maintainer comment on #3850: a move made while the session was between
/// turns is deferred; when the next prompt brings up the account menu, the
/// same hook answers it without waiting for a turn to end.
#[test]
fn a_deferred_move_is_answered_when_the_menu_shows_at_the_next_turn() {
    // The capture at the deferral, then the read as the watch starts.
    let screens = [
        IDLE.to_string(),
        IDLE.to_string(),
        account_menu(0, true),
        account_menu(1, true),
        account_menu(2, true),
        account_menu(3, true),
        confirmation(false, true, false),
    ];
    let screens: Vec<&str> = screens.iter().map(String::as_str).collect();
    let mut d = Fake::new(None)
        .screens(&screens)
        .events(&[Event::Swap, Event::Prompted]);
    d.cycle = Some(cycle("swapped", "work"));
    d.swaps.push_back(SwapRecord {
        swapped_at: START + 30,
        ..moved(5, 0)
    });
    d.next_prompt = Some(START + 480);
    let (code, err) = run(&mut d);
    assert_eq!((code, err.as_str()), (0, ""));
    assert_eq!(
        d.keys,
        vec![Key::Down, Key::Down, Key::Down, Key::Enter, Key::Enter]
    );
    assert_eq!(
        d.lines,
        vec![
            (Outcome::NotResumed, Some(MOVE_DEFERRED.to_string())),
            (Outcome::ResumedKeys, Some(CONFIRM_ANSWERED.to_string()))
        ]
    );
    assert_eq!(d.guard.deferred, None, "the answered deferral is taken");
}

// ── Keys on their way, part-drawn frames, and the draw budget ──────────────
// Crusty review of PR #3870: a capture may be taken before the hook's last
// key took effect, or while Claude Code is partway through drawing a
// screen. The walk sends one key per step and acts only on a capture that
// shows what the keys already sent should have made it show.

/// Concern 1: after Enter on the menu, a frame caught part-drawn is not the
/// session going on. The walk waits for the confirmation screen and answers
/// it; nothing but Enter on `Continue` ends it as `resumed-keys`.
#[test]
fn a_part_drawn_frame_after_the_menus_enter_waits_for_the_confirmation() {
    let part = "Copy this session to work@\n";
    let screens = [
        account_menu(3, true),
        part.to_string(),
        String::new(),
        confirmation(false, false, false),
        confirmation(false, true, false),
    ];
    let screens: Vec<&str> = screens.iter().map(String::as_str).collect();
    let mut d = Fake::new(Some(moved(4, 120))).screens(&screens);
    run(&mut d);
    assert_eq!(d.keys, vec![Key::Enter, Key::Up, Key::Enter]);
    assert_eq!(
        d.lines,
        vec![(Outcome::ResumedKeys, Some(CONFIRM_ANSWERED.to_string()))]
    );
}

/// Concern 1: when no confirmation screen shows after the menu's Enter,
/// the walk never logs `resumed-keys`; after MAX_DRAWS draws it ends with
/// the confirmation left for a person.
#[test]
fn no_confirmation_after_the_menus_enter_is_never_logged_as_resumed() {
    let mut d = Fake::new(Some(moved(4, 120))).screens(&[&account_menu(3, true), RUNNING]);
    run(&mut d);
    assert_eq!(d.keys, vec![Key::Enter]);
    assert_eq!(
        d.lines,
        vec![(
            Outcome::ScreenUnrecognised,
            Some(CONFIRM_UNPROVEN.to_string())
        )]
    );
    assert_eq!(d.captures as usize, 1 + MAX_DRAWS);
}

/// Concern 1: the menu still on screen after its Enter is the Enter on its
/// way. It gets no second Enter, which would otherwise land on the
/// confirmation screen's `Go Back`.
#[test]
fn the_menu_redrawn_after_its_enter_gets_no_second_enter() {
    let screens = [
        account_menu(3, true),
        account_menu(3, true),
        confirmation(false, false, false),
        confirmation(false, true, false),
    ];
    let screens: Vec<&str> = screens.iter().map(String::as_str).collect();
    let mut d = Fake::new(Some(moved(4, 120))).screens(&screens);
    run(&mut d);
    assert_eq!(d.keys, vec![Key::Enter, Key::Up, Key::Enter]);
    assert_eq!(d.outcomes(), vec![Outcome::ResumedKeys]);
}

/// Concern 1: without a pane watch, Enter on the menu is still sent (the
/// step the hook took before the walk), but the confirmation it brings up
/// cannot be read, so the log says it was left, not that the session went
/// on.
#[test]
fn the_menus_enter_without_a_watch_is_not_logged_as_resumed() {
    let mut d = Fake::new(Some(moved(4, 120))).screens(&[&account_menu(3, true)]);
    d.can_watch = false;
    run(&mut d);
    assert_eq!(d.keys, vec![Key::Enter]);
    assert_eq!(
        d.lines,
        vec![(
            Outcome::ScreenUnrecognised,
            Some(CONFIRM_UNPROVEN.to_string())
        )]
    );
}

/// Concern 2: a capture taken after the first Down but before the second
/// landed shows the cursor one line short. Exactly one key is ever on its
/// way, so the hook waits instead of adding Downs to it, and the cursor
/// cannot overshoot the target (the last option) and wrap to `Exit`.
#[test]
fn a_capture_that_misses_a_key_on_its_way_adds_no_keys() {
    let screens = [
        account_menu(0, true),
        account_menu(0, true),
        account_menu(1, true),
        account_menu(1, true),
        account_menu(2, true),
        account_menu(3, true),
        confirmation(false, false, false),
        confirmation(false, true, false),
    ];
    let screens: Vec<&str> = screens.iter().map(String::as_str).collect();
    let mut d = Fake::new(Some(moved(4, 120))).screens(&screens);
    run(&mut d);
    assert_eq!(
        d.keys,
        vec![
            Key::Down,
            Key::Down,
            Key::Down,
            Key::Enter,
            Key::Up,
            Key::Enter
        ]
    );
    assert_eq!(d.outcomes(), vec![Outcome::ResumedKeys]);
}

/// Concern 2: a cursor that lands where no key of the hook's put it (a
/// wrapped or extra move, or a person's key) is not walked from: no Enter,
/// and the menu is left for a person.
#[test]
fn a_cursor_where_the_hooks_keys_did_not_put_it_gets_no_enter() {
    for wrong in [2, 3] {
        let screens = [account_menu(0, true), account_menu(wrong, true)];
        let screens: Vec<&str> = screens.iter().map(String::as_str).collect();
        let mut d = Fake::new(Some(moved(4, 120))).screens(&screens);
        run(&mut d);
        assert_eq!(d.keys, vec![Key::Down]);
        assert!(!d.keys.contains(&Key::Enter));
        assert_eq!(
            d.lines,
            vec![(
                Outcome::ScreenUnrecognised,
                Some(SELECTION_UNPROVEN.to_string())
            )]
        );
    }
}

/// Concern 3: after a deferred move, the hook reads at most MAX_DRAWS
/// draws of the session's next turn. A turn that runs without a move
/// screen ends the watch (`moved-on`, `draws-spent`), and the deferral is
/// left for the session's next hook.
#[test]
fn a_deferred_moves_watch_reads_a_bounded_number_of_draws() {
    let mut screens = vec![IDLE.to_string(), IDLE.to_string()];
    screens.extend(std::iter::repeat_n(RUNNING.to_string(), 4 * MAX_DRAWS));
    let screens: Vec<&str> = screens.iter().map(String::as_str).collect();
    let mut d = Fake::new(None)
        .screens(&screens)
        .events(&[Event::Swap, Event::Prompted]);
    d.cycle = Some(cycle("swapped", "work"));
    d.swaps.push_back(SwapRecord {
        swapped_at: START + 30,
        ..moved(5, 0)
    });
    d.next_prompt = Some(START + 480);
    run(&mut d);
    assert!(d.keys.is_empty());
    assert_eq!(
        d.lines,
        vec![
            (Outcome::NotResumed, Some(MOVE_DEFERRED.to_string())),
            (Outcome::MovedOn, Some(DRAWS_SPENT.to_string())),
        ]
    );
    // The idle capture, the read as the watch starts, the one at the
    // prompt, and MAX_DRAWS draws.
    assert_eq!(d.captures as usize, 3 + MAX_DRAWS);
    assert_eq!(d.guard.deferred, Some(START + 30), "left for the next hook");
    assert_eq!(d.unwatched, 1, "the pane watch ends with the hook");
}

/// Concern 3: a second prompt while the deferred move's watch runs means
/// the first was taken, so no menu held the session: the watch ends at
/// once, and the deferral is left for the session's next hook.
#[test]
fn a_second_prompt_ends_a_deferred_moves_watch() {
    let screens = [IDLE, IDLE, RUNNING, RUNNING];
    let mut d = Fake::new(None).screens(&screens).events(&[
        Event::Swap,
        Event::Prompted,
        Event::Redrawn,
        Event::Prompted,
    ]);
    d.cycle = Some(cycle("swapped", "work"));
    d.swaps.push_back(SwapRecord {
        swapped_at: START + 30,
        ..moved(5, 0)
    });
    d.next_prompt = Some(START + 480);
    d.second_prompt = Some(START + 900);
    run(&mut d);
    assert!(d.keys.is_empty());
    assert_eq!(
        d.lines,
        vec![
            (Outcome::NotResumed, Some(MOVE_DEFERRED.to_string())),
            (Outcome::MovedOn, None),
        ]
    );
    assert_eq!(
        d.captures, 4,
        "the idle capture, the watch start's, the prompt's, one draw"
    );
    assert_eq!(d.guard.deferred, Some(START + 30));
}

// ── A deferred move's watch: walk ownership and a second check ─────────────
// Crusty review of PR #3870, round 3.

/// The deferred-move scenario: the hook defers a rotator move at START+30,
/// then the session's next prompt (START+480) brings up the account menu.
fn deferred_to_menu(menu_screens: &[String]) -> Fake {
    // The capture at the deferral, then the read as the watch starts.
    let mut screens = vec![IDLE.to_string(), IDLE.to_string()];
    screens.extend(menu_screens.iter().cloned());
    let screens: Vec<&str> = screens.iter().map(String::as_str).collect();
    let mut d = Fake::new(None)
        .screens(&screens)
        .events(&[Event::Swap, Event::Prompted]);
    d.cycle = Some(cycle("swapped", "work"));
    d.swaps.push_back(SwapRecord {
        swapped_at: START + 30,
        ..moved(5, 0)
    });
    d.next_prompt = Some(START + 480);
    d
}

/// Concern 1: the refused turn's own `Stop` starts a newer hook just as the
/// menu shows. The deferral is already taken, so the newer hook cannot take
/// the move; the hook walking it does not stand down between two keys, and
/// the menu is not left half-walked.
#[test]
fn a_newer_hook_between_two_keys_does_not_end_a_deferred_walk() {
    let mut d = deferred_to_menu(&[
        account_menu(0, true),
        account_menu(1, true),
        account_menu(2, true),
        account_menu(3, true),
        confirmation(false, true, false),
    ]);
    // After the first Down, the second hook claims the session.
    d.events.push_back(Event::Superseded);
    d.second_stop = Some(Vec::new());
    let (code, err) = run(&mut d);
    assert_eq!((code, err.as_str()), (0, ""));
    let second = d.second_stop.take().unwrap();
    assert_eq!(
        second,
        vec![(Outcome::NoCapacityTimeout, None)],
        "the newer hook ran, found no move it could take, and waited"
    );
    let waiter = d.guard.waiters.get(&session_key(SESSION_ID)).copied();
    assert_ne!(
        waiter.map(|[_, start]| start),
        Some(START),
        "the waiter marker was replaced mid-walk"
    );
    assert_eq!(
        d.keys,
        vec![Key::Down, Key::Down, Key::Down, Key::Enter, Key::Enter],
        "the walk went on to the confirmation"
    );
    assert_eq!(
        d.lines,
        vec![
            (Outcome::NotResumed, Some(MOVE_DEFERRED.to_string())),
            (Outcome::ResumedKeys, Some(CONFIRM_ANSWERED.to_string())),
        ]
    );
}

/// Concern 1, before the walk: a hook that has not taken the deferral or
/// claimed the move still stands down to a newer waiter.
#[test]
fn a_newer_hook_before_any_move_still_supersedes() {
    let mut d = Fake::new(None).events(&[Event::Superseded]);
    d.second_stop = Some(Vec::new());
    run(&mut d);
    assert_eq!(
        d.lines,
        vec![(Outcome::MovedOn, Some(SUPERSEDED.to_string()))]
    );
}

/// Concern 2: a hand switch made during the deferred move's watch replaces
/// the swap record. When the menu shows, the move no longer qualifies, so
/// the menu gets no keys.
#[test]
fn a_hand_switch_during_a_deferred_watch_gets_no_keys() {
    let mut d = deferred_to_menu(&[account_menu(0, true)]);
    d.events = [Event::Swap, Event::Swap, Event::Prompted].into();
    d.swaps.push_back(SwapRecord {
        swapped_at: START + 200,
        rotator_plan_move: false,
        from_login: "work".into(),
        live_login: "spare".into(),
        ..moved(6, 0)
    });
    let (code, err) = run(&mut d);
    assert_eq!((code, err.as_str()), (0, ""));
    assert!(d.keys.is_empty(), "keys: {:?}", d.keys);
    assert_eq!(
        d.lines,
        vec![
            (Outcome::NotResumed, Some(MOVE_DEFERRED.to_string())),
            (Outcome::NotResumed, Some(DEFERRAL_DROPPED.to_string())),
        ]
    );
    assert_eq!(d.guard.deferred, None, "the dropped deferral is taken");
}

/// Concern 2: a move onto the API-key tier is never answered, even when
/// the menu shows for a deferral made before it.
#[test]
fn a_move_onto_an_api_key_login_during_a_deferred_watch_gets_no_keys() {
    let mut d = deferred_to_menu(&[account_menu(0, true)]);
    d.events = [Event::Swap, Event::Swap, Event::Prompted].into();
    d.swaps
        .push_back(credit_moved("work", "keyed", Some(API_KEY_TIER)));
    run(&mut d);
    assert!(d.keys.is_empty(), "keys: {:?}", d.keys);
    assert_eq!(
        d.lines.last(),
        Some(&(Outcome::NotResumed, Some(DEFERRAL_DROPPED.to_string())))
    );
}

/// Concern 2: auto-switch turned off during the deferred move's watch: the
/// menu that shows at the next prompt gets no keys.
#[test]
fn auto_switch_turned_off_during_a_deferred_watch_gets_no_keys() {
    let mut d = deferred_to_menu(&[account_menu(0, true)]);
    d.off_at_prompt = true;
    run(&mut d);
    assert!(d.keys.is_empty(), "keys: {:?}", d.keys);
    assert_eq!(
        d.lines,
        vec![
            (Outcome::NotResumed, Some(MOVE_DEFERRED.to_string())),
            (Outcome::Disabled, None),
        ]
    );
}

/// The deferral was taken by a newer hook before the menu showed: that
/// hook answers the move, and this one ends without keys.
#[test]
fn a_deferral_taken_by_a_newer_hook_is_not_walked_twice() {
    let mut d = deferred_to_menu(&[account_menu(0, true)]);
    // The newer hook takes the record between the prompt and the capture.
    d.guard_take_at_prompt = true;
    run(&mut d);
    assert!(d.keys.is_empty(), "keys: {:?}", d.keys);
    assert_eq!(
        d.lines.last(),
        Some(&(Outcome::MovedOn, Some(SUPERSEDED.to_string())))
    );
}

// ── Round 1 rulings on the deferred wait ───────────────────────────────────

/// Ruling 4: the menu can show before the prompt's marker is written (the
/// order read from Claude Code's script, not observed). The watch starts
/// at the deferral, so a menu that shows with no prompt marker is walked.
#[test]
fn a_menu_that_shows_before_the_prompt_marker_is_answered() {
    let screens = [
        IDLE.to_string(),
        // The prompt being typed, then the menu with no marker written.
        "> refactor the pa\n".to_string(),
        account_menu(0, true),
        account_menu(1, true),
        account_menu(2, true),
        account_menu(3, true),
        confirmation(false, true, false),
    ];
    let screens: Vec<&str> = screens.iter().map(String::as_str).collect();
    let mut d = Fake::new(None).screens(&screens).events(&[Event::Swap]);
    d.cycle = Some(cycle("swapped", "work"));
    d.swaps.push_back(SwapRecord {
        swapped_at: START + 30,
        ..moved(5, 0)
    });
    let (code, err) = run(&mut d);
    assert_eq!((code, err.as_str()), (0, ""));
    assert_eq!(
        d.keys,
        vec![Key::Down, Key::Down, Key::Down, Key::Enter, Key::Enter]
    );
    assert_eq!(
        d.lines,
        vec![
            (Outcome::NotResumed, Some(MOVE_DEFERRED.to_string())),
            (Outcome::ResumedKeys, Some(CONFIRM_ANSWERED.to_string()))
        ]
    );
    assert_eq!(d.guard.deferred, None, "the answered deferral is taken");
}

/// Crusty turn-010, concern 1: a person types the next prompt long after
/// the deferral, one draw per keystroke, and the menu shows before the
/// prompt marker is written. Draws of the input screen are not counted, so
/// the menu after more than MAX_DRAWS of them is still read and answered,
/// with no marker at all.
#[test]
fn a_menu_after_more_typing_draws_than_the_budget_is_answered() {
    let typed = 3 * MAX_DRAWS;
    let mut screens = vec![IDLE.to_string()];
    let prompt = "refactor the parser so nested lists read in one pass";
    for i in 0..typed {
        let draft = &prompt[..1 + i % prompt.len()];
        screens.push(IDLE.replace("\n>\n", &format!("\n> {draft}\n")));
    }
    screens.extend([
        account_menu(0, true),
        account_menu(1, true),
        account_menu(2, true),
        account_menu(3, true),
        confirmation(false, true, false),
    ]);
    for frame in &screens[..=typed] {
        assert_eq!(
            classify(frame.as_bytes()),
            MoveScreen::Unrecognised(AT_PROMPT)
        );
    }
    let screens: Vec<&str> = screens.iter().map(String::as_str).collect();
    let mut d = Fake::new(None).screens(&screens).events(&[Event::Swap]);
    d.cycle = Some(cycle("swapped", "work"));
    d.swaps.push_back(SwapRecord {
        swapped_at: START + 30,
        ..moved(5, 0)
    });
    let (code, err) = run(&mut d);
    assert_eq!((code, err.as_str()), (0, ""));
    assert_eq!(
        d.keys,
        vec![Key::Down, Key::Down, Key::Down, Key::Enter, Key::Enter]
    );
    assert_eq!(
        d.lines,
        vec![
            (Outcome::NotResumed, Some(MOVE_DEFERRED.to_string())),
            (Outcome::ResumedKeys, Some(CONFIRM_ANSWERED.to_string()))
        ]
    );
    assert_eq!(d.guard.deferred, None, "the answered deferral is taken");
}

/// Crusty turn-010, concern 2: a pane that cannot be watched at the
/// deferral (here it already has a pipe) is logged with the reason, and the
/// second refusal at the prompt ends the hook with that reason too.
#[test]
fn a_deferral_whose_pane_cannot_be_watched_says_why() {
    let mut d = Fake::new(None)
        .screens(&[IDLE])
        .events(&[Event::Swap, Event::Prompted]);
    d.cycle = Some(cycle("swapped", "work"));
    d.swaps.push_back(SwapRecord {
        swapped_at: START + 30,
        ..moved(5, 0)
    });
    d.next_prompt = Some(START + 480);
    d.can_watch = false;
    run(&mut d);
    assert!(d.keys.is_empty());
    assert_eq!(
        d.lines,
        vec![
            (Outcome::NotResumed, Some(MOVE_DEFERRED.to_string())),
            (Outcome::NotResumed, Some("AlreadyExists".to_string())),
            (Outcome::MovedOn, Some("AlreadyExists".to_string())),
        ]
    );
    assert_eq!(d.guard.deferred, Some(START + 30), "left for the next hook");
}

/// Crusty turn-011, concern 1: only a capture that positively shows the
/// idle input screen is `at-prompt`. A running turn whose working line
/// lacks `esc to interrupt` (cut off by a narrow pane, or reworded) is not,
/// and neither is a prompt just submitted with nothing drawn under it, nor
/// a screen with no input line under its rule. A boxed input line with a
/// draft, under a finished reply with continuation lines, is.
#[test]
fn only_a_positively_idle_input_screen_is_at_prompt() {
    for glyph in ["✻", "✶", "·", "*", "⠋"] {
        assert_eq!(
            classify(SPINNER_CUT.replace("{frame}", glyph).as_bytes()),
            MoveScreen::Unrecognised(SCREEN_UNKNOWN),
            "{glyph}"
        );
    }
    let submitted = "● Done.\n> next thing\n\n────────\n>\n";
    assert_eq!(
        classify(submitted.as_bytes()),
        MoveScreen::Unrecognised(SCREEN_UNKNOWN)
    );
    let no_input = "● Done.\n────────\n  ? for shortcuts\n";
    assert_eq!(
        classify(no_input.as_bytes()),
        MoveScreen::Unrecognised(SCREEN_UNKNOWN)
    );
    let boxed =
        "⏺ Done: the parser\n  reads nested lists.\n\n╭──────╮\n│ > fix the te │\n╰──────╯\n";
    assert_eq!(
        classify(boxed.as_bytes()),
        MoveScreen::Unrecognised(AT_PROMPT)
    );
}

/// Crusty turn-011, concern 1: before the prompt marker, a turn runs whose
/// working line has no `esc to interrupt`. Its spinner frames are not the
/// idle input screen, so each one counts: after MAX_DRAWS of them the watch
/// reads no more draws until a prompt, and a menu drawn later is not read
/// by this hook (the deferral is left for the next one).
#[test]
fn spinner_frames_without_the_running_phrase_spend_the_budget() {
    let glyphs = ["✻", "✶", "✳", "✢", "·"];
    let mut screens = vec![IDLE.to_string()];
    for i in 0..4 * MAX_DRAWS {
        screens.push(SPINNER_CUT.replace("{frame}", glyphs[i % glyphs.len()]));
    }
    screens.push(account_menu(0, true));
    for frame in &screens[1..] {
        assert_ne!(
            classify(frame.as_bytes()),
            MoveScreen::Unrecognised(AT_PROMPT)
        );
    }
    let screens: Vec<&str> = screens.iter().map(String::as_str).collect();
    let mut events = vec![Event::Swap];
    events.extend(std::iter::repeat_n(Event::Redrawn, 4 * MAX_DRAWS + 1));
    let mut d = Fake::new(None).screens(&screens).events(&events);
    d.cycle = Some(cycle("swapped", "work"));
    d.swaps.push_back(SwapRecord {
        swapped_at: START + 30,
        ..moved(5, 0)
    });
    run(&mut d);
    assert!(d.keys.is_empty());
    // The idle capture at the deferral, the read as the watch starts, then
    // MAX_DRAWS spinner frames.
    assert_eq!(d.captures as usize, 2 + MAX_DRAWS);
    assert_eq!(
        d.lines.first(),
        Some(&(Outcome::NotResumed, Some(MOVE_DEFERRED.to_string())))
    );
    assert_eq!(d.guard.deferred, Some(START + 30), "left for the next hook");
}

/// Ruling 4: before the prompt marker, draws that do not show the input
/// screen (here a turn running with no prompt typed) are counted, to at
/// most MAX_DRAWS; later ones are not read until the prompt marker, which
/// starts a second budget of the same size.
#[test]
fn draws_before_the_prompt_marker_have_their_own_budget() {
    let mut screens = vec![IDLE.to_string()];
    screens.extend(std::iter::repeat_n(RUNNING.to_string(), 4 * MAX_DRAWS));
    let screens: Vec<&str> = screens.iter().map(String::as_str).collect();
    let mut events = vec![Event::Swap];
    events.extend(std::iter::repeat_n(Event::Redrawn, MAX_DRAWS + 5));
    events.push(Event::Prompted);
    let mut d = Fake::new(None).screens(&screens).events(&events);
    d.cycle = Some(cycle("swapped", "work"));
    d.swaps.push_back(SwapRecord {
        swapped_at: START + 30,
        ..moved(5, 0)
    });
    d.next_prompt = Some(START + 9_000);
    run(&mut d);
    assert!(d.keys.is_empty());
    assert_eq!(
        d.lines,
        vec![
            (Outcome::NotResumed, Some(MOVE_DEFERRED.to_string())),
            (Outcome::MovedOn, Some(DRAWS_SPENT.to_string())),
        ]
    );
    // The idle capture, the read as the watch starts, MAX_DRAWS before the
    // prompt, the prompt's own capture and MAX_DRAWS after it.
    assert_eq!(d.captures as usize, 3 + 2 * MAX_DRAWS);
    assert_eq!(d.guard.deferred, Some(START + 30), "left for the next hook");
}

/// Ruling 5: a second rotator move while the deferred move waits. The
/// record is read again, and the newer move, which qualifies from the
/// deferral's time, is the one the menu answers.
#[test]
fn a_second_rotator_move_during_the_deferred_wait_is_answered() {
    let mut d = deferred_to_menu(&[
        account_menu(0, true),
        account_menu(1, true),
        account_menu(2, true),
        account_menu(3, true),
        confirmation(false, true, false),
    ]);
    d.events = [Event::Swap, Event::Swap, Event::Prompted].into();
    d.swaps.push_back(SwapRecord {
        swapped_at: START + 100,
        from_login: "third".into(),
        ..moved(6, 0)
    });
    let (code, err) = run(&mut d);
    assert_eq!((code, err.as_str()), (0, ""));
    assert_eq!(
        d.keys,
        vec![Key::Down, Key::Down, Key::Down, Key::Enter, Key::Enter]
    );
    assert_eq!(
        d.lines,
        vec![
            (Outcome::NotResumed, Some(MOVE_DEFERRED.to_string())),
            (Outcome::ResumedKeys, Some(CONFIRM_ANSWERED.to_string()))
        ]
    );
    let newer = move_event_key(SESSION_ID, 6, "work", START + 100);
    assert!(
        d.guard.events.contains(&newer),
        "claimed under the newer move"
    );
    assert_eq!(d.guard.deferred, None, "the answered deferral is taken");
}

/// Ruling 6: a copy to a new conversation id moves the session's waiter
/// name to that id. A hook that still waits under the old id reads no name
/// and ends as superseded.
#[test]
fn a_waiter_whose_name_was_moved_by_a_copy_ends_as_superseded() {
    let mut d = Fake::new(None).events(&[Event::Superseded, Event::Swap]);
    d.swaps.push_back(moved(4, -90));
    d.copy_at_superseded = true;
    run(&mut d);
    assert!(d.keys.is_empty(), "keys: {:?}", d.keys);
    assert_eq!(
        d.lines,
        vec![(Outcome::MovedOn, Some(SUPERSEDED.to_string()))]
    );
}

// ── Round 2 rulings on the deferred wait ───────────────────────────────────

/// Ruling 1: an idle input screen that redraws by itself (a status line on
/// an interval) before the prompt marker. Its draws are read up to
/// MAX_PROMPT_DRAWS, later ones are not read, and the marker reads again:
/// the menu that shows for that prompt is answered.
#[test]
fn idle_screen_draws_past_their_budget_are_not_read_until_the_marker() {
    let mut screens = vec![IDLE.to_string(); 2 + MAX_PROMPT_DRAWS];
    screens.extend([
        account_menu(0, true),
        account_menu(1, true),
        account_menu(2, true),
        account_menu(3, true),
        confirmation(false, true, false),
    ]);
    let screens: Vec<&str> = screens.iter().map(String::as_str).collect();
    let mut events = vec![Event::Swap];
    events.extend(std::iter::repeat_n(Event::Redrawn, MAX_PROMPT_DRAWS + 50));
    events.push(Event::Prompted);
    let mut d = Fake::new(None).screens(&screens).events(&events);
    d.cycle = Some(cycle("swapped", "work"));
    d.swaps.push_back(SwapRecord {
        swapped_at: START + 30,
        ..moved(5, 0)
    });
    d.next_prompt = Some(START + 90_000);
    let (code, err) = run(&mut d);
    assert_eq!((code, err.as_str()), (0, ""));
    // The capture at the deferral, the read as the watch starts, then
    // MAX_PROMPT_DRAWS idle draws; the 50 after them are not read. The
    // marker's read and the walk's draws read the five move screens.
    assert_eq!(d.captures as usize, 2 + MAX_PROMPT_DRAWS + 5);
    assert_eq!(
        d.keys,
        vec![Key::Down, Key::Down, Key::Down, Key::Enter, Key::Enter]
    );
    assert_eq!(
        d.lines.last(),
        Some(&(Outcome::ResumedKeys, Some(CONFIRM_ANSWERED.to_string())))
    );
    assert_eq!(d.guard.deferred, None, "the answered deferral is taken");
}

/// Ruling 1: with no marker, an idle screen that goes on redrawing is read
/// at most MAX_PROMPT_DRAWS times, and the deferral is left for the next
/// hook.
#[test]
fn an_idle_screen_that_keeps_redrawing_stops_being_read() {
    let screens = vec![IDLE.to_string(); 4 * MAX_PROMPT_DRAWS];
    let screens: Vec<&str> = screens.iter().map(String::as_str).collect();
    let mut events = vec![Event::Swap];
    events.extend(std::iter::repeat_n(Event::Redrawn, 3 * MAX_PROMPT_DRAWS));
    let mut d = Fake::new(None).screens(&screens).events(&events);
    d.cycle = Some(cycle("swapped", "work"));
    d.swaps.push_back(SwapRecord {
        swapped_at: START + 30,
        ..moved(5, 0)
    });
    run(&mut d);
    assert!(d.keys.is_empty());
    assert_eq!(d.captures as usize, 2 + MAX_PROMPT_DRAWS);
    assert_eq!(d.guard.deferred, Some(START + 30), "left for the next hook");
}

/// Ruling 3: the menu is drawn between the capture at the deferral and the
/// start of the pane watch, and the pane draws nothing more until keys
/// reach it. The read as the watch starts sees the menu, and the move is
/// answered with no prompt marker and no draw after the watch began.
#[test]
fn a_menu_drawn_before_the_watch_starts_is_answered() {
    let screens = [
        IDLE.to_string(),
        account_menu(0, true),
        account_menu(1, true),
        account_menu(2, true),
        account_menu(3, true),
        confirmation(false, true, false),
    ];
    let screens: Vec<&str> = screens.iter().map(String::as_str).collect();
    let mut d = Fake::new(None).screens(&screens).events(&[Event::Swap]);
    d.cycle = Some(cycle("swapped", "work"));
    d.swaps.push_back(SwapRecord {
        swapped_at: START + 30,
        ..moved(5, 0)
    });
    d.quiet_until_keys = true;
    let (code, err) = run(&mut d);
    assert_eq!((code, err.as_str()), (0, ""));
    assert_eq!(
        d.keys,
        vec![Key::Down, Key::Down, Key::Down, Key::Enter, Key::Enter]
    );
    assert_eq!(
        d.lines,
        vec![
            (Outcome::NotResumed, Some(MOVE_DEFERRED.to_string())),
            (Outcome::ResumedKeys, Some(CONFIRM_ANSWERED.to_string()))
        ]
    );
    assert_eq!(d.guard.deferred, None, "the answered deferral is taken");
}

/// Ruling 4: the first frame of the menu in the deferred watch is caught
/// part-drawn, with no cursor line yet. The watch reads on, and the next
/// frame, with the cursor proved, is walked.
#[test]
fn a_part_drawn_first_menu_frame_does_not_end_the_deferred_watch() {
    let part = account_menu(usize::MAX, true);
    assert_eq!(classify(part.as_bytes()), MoveScreen::MenuSelectionUnproven);
    let mut d = deferred_to_menu(&[
        part,
        account_menu(0, true),
        account_menu(1, true),
        account_menu(2, true),
        account_menu(3, true),
        confirmation(false, true, false),
    ]);
    let (code, err) = run(&mut d);
    assert_eq!((code, err.as_str()), (0, ""));
    assert_eq!(
        d.keys,
        vec![Key::Down, Key::Down, Key::Down, Key::Enter, Key::Enter]
    );
    assert_eq!(
        d.lines,
        vec![
            (Outcome::NotResumed, Some(MOVE_DEFERRED.to_string())),
            (Outcome::ResumedKeys, Some(CONFIRM_ANSWERED.to_string()))
        ]
    );
    assert_eq!(d.guard.deferred, None, "the answered deferral is taken");
}
