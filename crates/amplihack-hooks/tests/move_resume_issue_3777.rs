//! Issue #3777: `amplihack-hooks move-resume`, the `Stop` hook that goes on
//! with a session a rotator login move stopped. Events and screens are
//! scripted stand-ins: no real waiting, no files, no tmux.
//!
//! Cases from the issue:
//! - `Continue, and don't ask again` selected after a rotator move between
//!   plan logins: Enter, then, on the prompt event, the confirm answer.
//! - `Exit Claude Code` selected: no Enter, as the recorded keys show.
//! - a hand switch or an overflow move: no keys.
//! - an unproven screen: zero keys and `screen-unrecognised` with a detail.
//! - `nothing was sent` with a qualifying move: `resumed-keys` once.
//! - the path writes no limit accounting and never exits 2.

use amplihack_hooks::limit_resume::decide::{event_key, move_event_key, session_key};
use amplihack_hooks::limit_resume::guard::{CommitError, GuardStore, Resumes};
use amplihack_hooks::limit_resume::keys::{
    Key, Pane, PaneCheck, PromptScreen, RESUME_KEYS, ScreenCheck,
};
use amplihack_hooks::limit_resume::log::{LogEntry, LogWriteFailure};
use amplihack_hooks::limit_resume::move_resume::{
    CONFIRM_ANSWERED, MENU_ANSWERED, qualifies, run_with_io,
};
use amplihack_hooks::limit_resume::move_screen::{
    CONFIRM_UNPROVEN, MoveScreen, SELECTION_UNPROVEN, classify,
};
use amplihack_hooks::limit_resume::{Deps, Event, Outcome};
use amplihack_utils::rotator_status::CycleStatus;
use amplihack_utils::rotator_status::swap_record::{OverflowTarget, SwapReading, SwapRecord};
use std::collections::{HashSet, VecDeque};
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

// ── Stand-ins ───────────────────────────────────────────────────────────────

#[derive(Default)]
struct MemGuard {
    events: HashSet<String>,
    resumes: Vec<(String, i64)>,
    prompted: Option<i64>,
    released: u32,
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
}

impl Fake {
    fn new(record: Option<SwapRecord>) -> Self {
        Self {
            now: START,
            guard: MemGuard {
                prompted: Some(START - 300),
                ..MemGuard::default()
            },
            cycle: Some(cycle("swapped", "work")),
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
        Ok(())
    }
    fn wait_event(&mut self, _: i64) -> Event {
        self.now += 60;
        let e = self.events.pop_front().unwrap_or(Event::Deadline);
        if e == Event::Swap
            && let Some(r) = self.swaps.pop_front()
        {
            self.swap = Some(r);
        }
        e
    }
    fn read_swap(&mut self, _: i64) -> Option<SwapRecord> {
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

/// A rotator move from `spare` to `work`, made `ago` seconds before START.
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
    assert_eq!(
        classify(CONFIRM.as_bytes()),
        MoveScreen::ConfirmContinueSelected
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
fn dont_ask_again_selected_gets_enter_then_the_confirm_answer() {
    let menu = menu(1);
    let mut d = Fake::new(Some(moved(4, 120)))
        .screens(&[&menu, CONFIRM, RUNNING])
        .events(&[Event::Prompted, Event::Prompted]);
    let (code, err) = run(&mut d);
    assert_eq!((code, err.as_str()), (0, ""));
    assert_eq!(d.keys, vec![Key::Enter, Key::Enter]);
    assert_eq!(
        d.lines,
        vec![
            (Outcome::ResumedKeys, Some(MENU_ANSWERED.to_string())),
            (Outcome::ResumedKeys, Some(CONFIRM_ANSWERED.to_string())),
        ]
    );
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
fn a_confirm_screen_not_after_this_hooks_menu_answer_gets_no_keys() {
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
    let mut switched = Fake::new(Some(moved(4, 120))).screens(&[&menu]);
    switched.cycle = Some(cycle("switched", "work"));
    let mut overflow_record = Fake::new(Some(SwapRecord {
        overflow: Some(OverflowTarget {
            tier: 1,
            spend_block: false,
        }),
        ..moved(4, 120)
    }))
    .screens(&[&menu]);
    let mut overflow_cycle = Fake::new(Some(moved(4, 120))).screens(&[&menu]);
    overflow_cycle.cycle.as_mut().unwrap().overflow = Some("in".into());
    let mut platform = Fake::new(Some(moved(4, 120))).screens(&[&menu]);
    platform.cycle.as_mut().unwrap().platform_live = true;
    for d in [
        &mut switched,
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
fn an_unproven_screen_gets_zero_keys_and_a_detail() {
    for screen in ["", "$ ls\nREADME.md\n", RUNNING] {
        let mut d = Fake::new(Some(moved(4, 120))).screens(&[screen]);
        let (code, err) = run(&mut d);
        assert_eq!((code, err.as_str()), (0, ""));
        assert!(d.keys.is_empty());
        let (outcome, detail) = &d.lines[0];
        assert_eq!(*outcome, Outcome::ScreenUnrecognised);
        assert!(detail.as_deref().is_some_and(|s| !s.is_empty()));
    }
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
fn qualifies_needs_a_rotator_swap_onto_the_record_login() {
    let r = moved(4, 120);
    let c = cycle("swapped", "work");
    assert!(qualifies(&r, Some(&c), START - 300, None, START));
    assert!(!qualifies(&r, None, START - 300, None, START));
    assert!(!qualifies(
        &r,
        Some(&cycle("swapped", "spare")),
        START - 300,
        None,
        START
    ));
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
