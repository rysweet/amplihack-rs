//! Issue #3777: `amplihack-hooks move-resume`, the `Stop` hook that goes on
//! with a session a rotator login move stopped. Events and screens are
//! scripted stand-ins: no real waiting, no files, no tmux.
//!
//! Cases from the issue:
//! - `Continue, and don't ask again` selected after a rotator move between
//!   plan logins: Enter, and then nothing more. No event between steps has
//!   been shown, so the hook takes one step per move.
//! - `Exit Claude Code` selected: no Enter, as the recorded keys show.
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
    Key, Pane, PaneCheck, PromptScreen, RESUME_KEYS, SCREEN_UNKNOWN, SCREEN_UNREADABLE, ScreenCheck,
};
use amplihack_hooks::limit_resume::log::{LogEntry, LogWriteFailure};
use amplihack_hooks::limit_resume::move_resume::{
    DEFERRAL_DROPPED, INOTIFY_LOW, INOTIFY_RESERVE, INOTIFY_UNKNOWN, MENU_ANSWERED, MOVE_DEFERRED,
    NOT_INTERACTIVE, SUPERSEDED, qualifies, run_with_io,
};
use amplihack_hooks::limit_resume::move_screen::{
    CONFIRM_UNPROVEN, MoveScreen, SELECTION_UNPROVEN, classify,
};
use amplihack_hooks::limit_resume::{Deps, Event, Outcome};
use amplihack_utils::rotator_status::CycleStatus;
use amplihack_utils::rotator_status::swap_record::{OverflowTarget, SwapReading, SwapRecord};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io;
use std::path::Path;

const START: i64 = 1_792_592_000;
const SESSION_ID: &str = "8f0d7c1e-move";
const TMUX: &str = "/tmp/tmux-1000/default,4242,0";
const HOLDER: u32 = 31_337;

// ── Captured screens ────────────────────────────────────────────────────────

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
}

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
            captures: 0,
            second_stop: None,
            rival_at_arm: false,
            inotify_free: Some(128),
            armed: false,
            interactive: true,
            arms: 0,
            waits: 0,
            swap_reads: 0,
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
        true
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
        self.lines.push((e.outcome, e.detail.clone()));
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
        let e = self.events.pop_front().unwrap_or(Event::Deadline);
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
    assert_eq!(
        classify(menu(1).as_bytes()),
        MoveScreen::MenuDontAskSelected
    );
    assert_eq!(
        classify(menu(0).as_bytes()),
        MoveScreen::MenuSelectionUnproven
    );
    assert_eq!(
        classify(menu(2).as_bytes()),
        MoveScreen::MenuSelectionUnproven
    );
    assert_eq!(classify(CONFIRM.as_bytes()), MoveScreen::Confirm);
    assert_eq!(
        classify(IDLE.as_bytes()),
        MoveScreen::Unrecognised(SCREEN_UNKNOWN)
    );
    assert!(matches!(
        classify(RUNNING.as_bytes()),
        MoveScreen::Unrecognised(_)
    ));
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

#[test]
fn dont_ask_again_selected_gets_enter_and_the_hook_ends() {
    let menu = menu(1);
    let mut d = Fake::new(Some(moved(4, 120)))
        .screens(&[&menu, CONFIRM])
        .events(&[Event::Prompted]);
    let (code, err) = run(&mut d);
    assert_eq!((code, err.as_str()), (0, ""));
    assert_eq!(d.keys, vec![Key::Enter]);
    assert_eq!(
        d.lines,
        vec![(Outcome::ResumedKeys, Some(MENU_ANSWERED.to_string()))]
    );
    // One capture and no wait after the keys: the confirm screen is not
    // read and no event is consumed.
    assert_eq!(d.captures, 1);
    assert_eq!(d.events.len(), 1);
}

#[test]
fn exit_claude_code_selected_never_gets_enter() {
    for selected in [0, 2] {
        let menu = menu(selected);
        let mut d = Fake::new(Some(moved(4, 120))).screens(&[&menu]);
        let (code, _) = run(&mut d);
        assert_eq!(code, 0);
        assert!(
            d.keys.is_empty(),
            "keys sent to a menu with option {selected} selected"
        );
        assert_eq!(
            d.lines,
            vec![(
                Outcome::ScreenUnrecognised,
                Some(SELECTION_UNPROVEN.to_string())
            )]
        );
    }
}

#[test]
fn the_confirm_screen_gets_no_keys() {
    let mut d = Fake::new(Some(moved(4, 120))).screens(&[CONFIRM]);
    run(&mut d);
    assert!(d.keys.is_empty());
    assert_eq!(
        d.lines,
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
        assert_eq!(
            d.lines,
            vec![(Outcome::NotResumed, Some(MOVE_DEFERRED.to_string()))]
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
        vec![(Outcome::NotResumed, Some(MOVE_DEFERRED.to_string()))]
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
        vec![(
            Outcome::ScreenUnrecognised,
            Some(SCREEN_UNKNOWN.to_string())
        )]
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
    let menu = menu(2);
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
