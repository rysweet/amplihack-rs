//! Issue #3852: after `move-resume` goes on through the account menu's
//! `Copy to <account> and continue`, the session runs under a new
//! conversation id, and the records the hooks keep for it follow that id.
//!
//! The hook is driven against screen text built from the strings in the
//! Claude Code release binaries, not captured from a live session (the
//! menu with only Exit, Change login and Copy, then the confirmation
//! screen), with a real
//! on-disk record store in a private folder. Panes, keys and events are
//! stand-ins: no tmux and no waiting.
//!
//! Cases:
//! - a copy hands the session's resume record and prompt marker to the new
//!   id at the new id's next prompt in the same pane;
//! - a move deferred for the old id is taken by the new id's next hook;
//! - going on with `Continue, and don't ask again` keeps the id, so no
//!   record moves;
//! - a prompt under another id in another pane takes nothing;
//! - a copy in a pane the hook's environment does not name still sends the
//!   keys, and logs that the records could not be tied to the new id;
//! - an unrelated session started later in the same pane, under another
//!   Claude Code process, takes nothing, and the copy is still there for
//!   the copied session's own next prompt;
//! - the prompt hook never waits on the commit lock: it tries it once,
//!   only for its own process's copy, and leaves the copy to the next
//!   `move-resume` hook when the lock is held.

use amplihack_hooks::limit_resume::decide::session_key;
use amplihack_hooks::limit_resume::guard::{FsGuard, GuardStore};
use amplihack_hooks::limit_resume::keys::{
    Key, Pane, PaneCheck, PromptScreen, ScreenCheck, copy_link,
};
use amplihack_hooks::limit_resume::log::{LogEntry, LogWriteFailure};
use amplihack_hooks::limit_resume::move_resume::{COPY_UNLINKED, DEFERRAL_DROPPED, run_with_io};
use amplihack_hooks::limit_resume::move_screen::{MoveScreen, classify};
use amplihack_hooks::limit_resume::{
    Deps, Event, Outcome, PROMPT_LOCK_TIMEOUT, record_prompt_in_pane_at,
};
use amplihack_utils::rotator_status::CycleStatus;
use amplihack_utils::rotator_status::swap_record::{SwapReading, SwapRecord};
use std::collections::VecDeque;
use std::io;
use std::path::Path;

const START: i64 = 1_792_592_000;
const OLD_ID: &str = "8f0d7c1e-before-copy";
const NEW_ID: &str = "8f0d7c1e-after-copy";
const TMUX: &str = "/tmp/tmux-1000/default,4242,0";
const HOLDER: u32 = 31_337;
/// The hook's ancestors, nearest first: the shell Claude Code ran the hook
/// through, then Claude Code itself, which holds the pane (`HOLDER`), with
/// their start times. A copy keeps the process, so the new id's hooks have
/// the same list.
const LINEAGE: &[[u64; 2]] = &[[31_400, 9_100], [HOLDER as u64, 9_000]];
/// The ancestors of an unrelated `claude` started later in the same pane:
/// another process, and so another start time, even should its id be the
/// same as the old one's.
const OTHER_LINEAGE: &[[u64; 2]] = &[[31_500, 12_100], [HOLDER as u64, 12_000]];

// ── Screens (built from the release binaries' strings) ──────────────────────

/// The account menu with `don't ask again` offered when `dont_ask` is set,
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

/// The confirmation screen after the copy option (`copy`) or `don't ask
/// again`, its cursor on `Continue` or `Go Back`.
fn confirmation(copy: bool, on_continue: bool) -> String {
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
    format!(
        "{title}\n\
         Continuing this conversation in a new account shares its history.\n\n\
         {cont}\n{back}\n"
    )
}

/// The walk through the menu with only Exit, Change login and Copy: one
/// draw per key.
fn copy_walk() -> Vec<String> {
    vec![
        account_menu(0, false),
        account_menu(1, false),
        account_menu(2, false),
        confirmation(true, false),
        confirmation(true, true),
    ]
}

/// The walk through the menu that offers `don't ask again`.
fn dont_ask_walk() -> Vec<String> {
    vec![
        account_menu(0, true),
        account_menu(1, true),
        account_menu(2, true),
        account_menu(3, true),
        confirmation(false, false),
        confirmation(false, true),
    ]
}

// ── Stand-in ────────────────────────────────────────────────────────────────

struct Fake {
    now: i64,
    guard: FsGuard,
    cycle: Option<CycleStatus>,
    swap: Option<SwapRecord>,
    events: VecDeque<Event>,
    screens: VecDeque<String>,
    pane: PaneCheck,
    /// What `copy_link` gives for the proved pane.
    link: Option<String>,
    keys: Vec<Key>,
    lines: Vec<(Outcome, Option<String>)>,
    /// The `keys-sent` lines a walk writes between its steps, as
    /// (`keys_sent`, `detail`), kept apart from the run's other lines.
    sent: Vec<(Option<u8>, Option<String>)>,
    watching: bool,
    /// What `lineage` gives: the hook's ancestors.
    lineage: Vec<[u64; 2]>,
}

impl Fake {
    fn new(root: &Path, swap: Option<SwapRecord>, screens: Vec<String>) -> Self {
        Self {
            now: START,
            guard: FsGuard::new(root),
            cycle: Some(cycle()),
            swap,
            events: VecDeque::new(),
            screens: screens.into(),
            pane: PaneCheck::Ready {
                pane: Pane::parse(Some(TMUX), Some("%7")).unwrap(),
                holder: HOLDER,
            },
            link: link("%7"),
            keys: Vec::new(),
            lines: Vec::new(),
            sent: Vec::new(),
            watching: false,
            lineage: LINEAGE.to_vec(),
        }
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
        Ok(())
    }
    fn wait_event(&mut self, _: i64) -> Event {
        self.now += 60;
        let idle = if self.watching {
            Event::Redrawn
        } else {
            Event::Deadline
        };
        self.events.pop_front().unwrap_or(idle)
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
        classify(self.screens.pop_front().unwrap_or_default().as_bytes())
    }
    fn watch_pane(&mut self, _: &Pane) -> io::Result<()> {
        self.watching = true;
        Ok(())
    }
    fn unwatch_pane(&mut self) {
        self.watching = false;
    }
    fn copy_link(&mut self, _: Option<&Pane>) -> Option<String> {
        self.link.clone()
    }
    fn lineage(&mut self) -> Vec<[u64; 2]> {
        self.lineage.clone()
    }
}

fn link(pane: &str) -> Option<String> {
    copy_link(Some(TMUX), Some(pane))
}

fn cycle() -> CycleStatus {
    CycleStatus {
        at: Some(START - 100),
        measured_at: Some(START - 130),
        outcome: Some("stayed".into()),
        alert: false,
        live: Some("work".into()),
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

fn run(d: &mut Fake, session_id: &str) {
    let payload = serde_json::json!({
        "hook_event_name": "Stop",
        "session_id": session_id,
        "transcript_path": "/nonexistent/transcript.jsonl",
        "stop_hook_active": false,
    })
    .to_string();
    let mut err = Vec::new();
    assert_eq!(run_with_io(payload.as_bytes(), &mut err, d), 0);
}

/// A private profile root whose old session prompted before the move.
fn root() -> tempfile::TempDir {
    let r = tempfile::tempdir().unwrap();
    FsGuard::new(r.path()).prepare(START - 400).unwrap();
    record_prompt_in_pane_at(
        r.path(),
        Some(OLD_ID),
        link("%7").as_deref(),
        LINEAGE,
        START - 300,
    );
    r
}

fn store(r: &tempfile::TempDir) -> FsGuard {
    FsGuard::new(r.path())
}

// ── Tests ───────────────────────────────────────────────────────────────────

/// The menu with only Exit, Change login and Copy is answered with Copy;
/// at the new id's next prompt in the same pane, the old id's resume record
/// and prompt marker are the new id's.
#[test]
fn a_copy_hands_the_sessions_records_to_the_new_conversation_id() {
    let r = root();
    let mut d = Fake::new(r.path(), Some(moved(4, 120)), copy_walk());
    run(&mut d, OLD_ID);
    assert_eq!(
        d.keys,
        vec![Key::Down, Key::Down, Key::Enter, Key::Up, Key::Enter]
    );
    assert_eq!(d.lines.last().map(|l| l.0), Some(Outcome::ResumedKeys));
    let (old, new) = (session_key(OLD_ID), session_key(NEW_ID));
    let resumed = store(&r).last_resume(&old).unwrap();
    assert!(resumed.is_some());

    record_prompt_in_pane_at(
        r.path(),
        Some(NEW_ID),
        link("%7").as_deref(),
        LINEAGE,
        d.now + 5,
    );

    let mut g = store(&r);
    assert_eq!(g.last_resume(&new).unwrap(), resumed);
    assert_eq!(g.last_resume(&old).unwrap(), None);
    assert_eq!(g.prompted_at(&new).unwrap(), Some(d.now + 5));
    assert_eq!(g.prompted_at(&old).unwrap(), None);
}

/// Ruling 7 on review round 1: when the hook's first capture is already
/// the copy form of the confirmation screen (something else chose Copy),
/// the form on screen marks the copy, and the new id's next prompt in the
/// same pane takes the old id's records.
#[test]
fn a_copy_confirmed_from_the_first_screen_hands_over_the_records() {
    let r = root();
    let screens = vec![confirmation(true, false), confirmation(true, true)];
    let mut d = Fake::new(r.path(), Some(moved(4, 120)), screens);
    run(&mut d, OLD_ID);
    assert_eq!(d.keys, vec![Key::Up, Key::Enter]);
    assert_eq!(d.lines.last().map(|l| l.0), Some(Outcome::ResumedKeys));
    let (old, new) = (session_key(OLD_ID), session_key(NEW_ID));
    let resumed = store(&r).last_resume(&old).unwrap();
    assert!(resumed.is_some());

    record_prompt_in_pane_at(
        r.path(),
        Some(NEW_ID),
        link("%7").as_deref(),
        LINEAGE,
        d.now + 5,
    );
    assert_eq!(store(&r).last_resume(&new).unwrap(), resumed);
    assert_eq!(store(&r).last_resume(&old).unwrap(), None);
}

/// The other form, confirmed from the first screen, keeps the id: no
/// record moves.
#[test]
fn a_dont_ask_confirmation_from_the_first_screen_moves_no_record() {
    let r = root();
    let screens = vec![confirmation(false, false), confirmation(false, true)];
    let mut d = Fake::new(r.path(), Some(moved(4, 120)), screens);
    run(&mut d, OLD_ID);
    assert_eq!(d.keys, vec![Key::Up, Key::Enter]);
    let old = session_key(OLD_ID);
    let resumed = store(&r).last_resume(&old).unwrap();
    assert!(resumed.is_some());

    record_prompt_in_pane_at(
        r.path(),
        Some(NEW_ID),
        link("%7").as_deref(),
        LINEAGE,
        d.now + 5,
    );
    assert_eq!(store(&r).last_resume(&old).unwrap(), resumed);
    assert_eq!(store(&r).last_resume(&session_key(NEW_ID)).unwrap(), None);
}

/// A move deferred for the old id is taken by the new id's next hook in
/// the same pane: it is offered once, under the new id.
#[test]
fn a_move_deferred_for_the_old_id_is_taken_under_the_new_id() {
    let r = root();
    let mut d = Fake::new(r.path(), Some(moved(4, 120)), copy_walk());
    run(&mut d, OLD_ID);
    // A later move the old id's hook saw while the session was idle.
    store(&r)
        .defer_move(&session_key(OLD_ID), START + 30)
        .unwrap();

    // The new id's first hook: the deferred move no longer qualifies, as
    // the record it reads is the one already answered.
    let mut next = Fake::new(r.path(), Some(moved(4, 120)), Vec::new());
    next.now = d.now + 60;
    run(&mut next, NEW_ID);
    assert!(
        next.lines
            .contains(&(Outcome::NotResumed, Some(DEFERRAL_DROPPED.to_string())))
    );
    assert!(next.keys.is_empty());
    let mut g = store(&r);
    assert_eq!(g.take_deferred_move(&session_key(OLD_ID)).unwrap(), None);
    assert_eq!(g.take_deferred_move(&session_key(NEW_ID)).unwrap(), None);
}

/// `Continue, and don't ask again` keeps the conversation id: a prompt
/// under another id in the pane takes no record.
#[test]
fn going_on_without_a_copy_moves_no_record() {
    let r = root();
    let mut d = Fake::new(r.path(), Some(moved(4, 120)), dont_ask_walk());
    run(&mut d, OLD_ID);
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
    let old = session_key(OLD_ID);
    let resumed = store(&r).last_resume(&old).unwrap();
    assert!(resumed.is_some());

    record_prompt_in_pane_at(
        r.path(),
        Some(NEW_ID),
        link("%7").as_deref(),
        LINEAGE,
        d.now + 5,
    );

    let mut g = store(&r);
    assert_eq!(g.last_resume(&old).unwrap(), resumed);
    assert_eq!(g.last_resume(&session_key(NEW_ID)).unwrap(), None);
}

/// A copy is followed only in its own pane: a prompt under another id in
/// another pane takes nothing, and the same pane's later prompt still can.
#[test]
fn a_copy_is_followed_only_in_its_own_pane() {
    let r = root();
    let mut d = Fake::new(r.path(), Some(moved(4, 120)), copy_walk());
    run(&mut d, OLD_ID);
    let old = session_key(OLD_ID);
    let resumed = store(&r).last_resume(&old).unwrap();

    record_prompt_in_pane_at(
        r.path(),
        Some("other-session"),
        link("%9").as_deref(),
        LINEAGE,
        d.now,
    );
    assert_eq!(store(&r).last_resume(&old).unwrap(), resumed);
    assert_eq!(
        store(&r)
            .last_resume(&session_key("other-session"))
            .unwrap(),
        None
    );

    record_prompt_in_pane_at(
        r.path(),
        Some(NEW_ID),
        link("%7").as_deref(),
        LINEAGE,
        d.now + 5,
    );
    assert_eq!(
        store(&r).last_resume(&session_key(NEW_ID)).unwrap(),
        resumed
    );
}

/// A copy in a pane the hook's environment does not name is still
/// confirmed; no link ties the records to the new id, and the log says so.
#[test]
fn a_copy_with_no_pane_link_is_confirmed_and_logged() {
    let r = root();
    let mut d = Fake::new(r.path(), Some(moved(4, 120)), copy_walk());
    d.link = None;
    run(&mut d, OLD_ID);
    assert_eq!(
        d.keys,
        vec![Key::Down, Key::Down, Key::Enter, Key::Up, Key::Enter]
    );
    assert!(
        d.lines
            .contains(&(Outcome::GuardFailed, Some(COPY_UNLINKED.to_string())))
    );
    assert_eq!(d.lines.last().map(|l| l.0), Some(Outcome::ResumedKeys));

    record_prompt_in_pane_at(
        r.path(),
        Some(NEW_ID),
        link("%7").as_deref(),
        LINEAGE,
        d.now + 5,
    );
    assert_eq!(store(&r).last_resume(&session_key(NEW_ID)).unwrap(), None);
}

/// The link names the pane on its tmux server: the same pane under another
/// client session index is the same link, another pane or server is not.
#[test]
fn the_pane_link_names_the_pane_on_its_server() {
    let here = copy_link(Some(TMUX), Some("%7")).unwrap();
    assert_eq!(here.len(), 64);
    assert_eq!(
        copy_link(Some("/tmp/tmux-1000/default,4242,3"), Some("%7")),
        Some(here.clone())
    );
    assert_ne!(copy_link(Some(TMUX), Some("%8")), Some(here.clone()));
    assert_ne!(
        copy_link(Some("/tmp/tmux-1000/other,5151,0"), Some("%7")),
        Some(here)
    );
    assert_eq!(copy_link(None, Some("%7")), None);
    assert_eq!(copy_link(Some(TMUX), Some("7")), None);
}

/// An unrelated `claude` started in the same pane after the copied session
/// ended is another process: its prompt takes none of the old session's
/// records, and takes no lock to find that out. The copied session's own
/// next prompt still takes them.
#[test]
fn an_unrelated_session_in_the_same_pane_takes_nothing() {
    let r = root();
    let mut d = Fake::new(r.path(), Some(moved(4, 120)), copy_walk());
    run(&mut d, OLD_ID);
    let old = session_key(OLD_ID);
    let resumed = store(&r).last_resume(&old).unwrap();
    assert!(resumed.is_some());

    record_prompt_in_pane_at(
        r.path(),
        Some("unrelated-session"),
        link("%7").as_deref(),
        OTHER_LINEAGE,
        d.now + 5,
    );
    let unrelated = session_key("unrelated-session");
    assert_eq!(store(&r).last_resume(&unrelated).unwrap(), None);
    assert_eq!(store(&r).last_resume(&old).unwrap(), resumed);

    // The unrelated session's move-resume hook takes nothing either.
    let mut other = Fake::new(r.path(), None, Vec::new());
    other.lineage = OTHER_LINEAGE.to_vec();
    other.now = d.now + 10;
    run(&mut other, "unrelated-session");
    assert_eq!(store(&r).last_resume(&unrelated).unwrap(), None);

    record_prompt_in_pane_at(
        r.path(),
        Some(NEW_ID),
        link("%7").as_deref(),
        LINEAGE,
        d.now + 20,
    );
    assert_eq!(
        store(&r).last_resume(&session_key(NEW_ID)).unwrap(),
        resumed
    );
}

/// With the commit lock held elsewhere, the copied session's prompt tries
/// it once and does not wait (`PROMPT_LOCK_TIMEOUT` is zero, so no sleep
/// or retry is on the prompt path), then still records the prompt and
/// leaves the copy for later; a prompt from any other process takes
/// nothing.
#[test]
fn the_prompt_hook_never_waits_on_the_lock() {
    use std::os::fd::AsRawFd;
    assert_eq!(PROMPT_LOCK_TIMEOUT, std::time::Duration::ZERO);
    let r = root();
    let mut d = Fake::new(r.path(), Some(moved(4, 120)), copy_walk());
    run(&mut d, OLD_ID);

    let lock = std::fs::File::open(store(&r).resume_dir().join("lock")).unwrap();
    // SAFETY: flock on an open descriptor; it reads no memory.
    assert_eq!(unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX) }, 0);

    // `PROMPT_LOCK_TIMEOUT` is zero, so each call tries the lock once.
    // Neither call takes the old records while the lock is held.
    record_prompt_in_pane_at(
        r.path(),
        Some("unrelated-session"),
        link("%7").as_deref(),
        OTHER_LINEAGE,
        d.now + 5,
    );
    record_prompt_in_pane_at(
        r.path(),
        Some(NEW_ID),
        link("%7").as_deref(),
        LINEAGE,
        d.now + 6,
    );
    let unrelated = session_key("unrelated-session");
    assert_eq!(store(&r).last_resume(&unrelated).unwrap(), None);
    let new = session_key(NEW_ID);
    assert_eq!(store(&r).prompted_at(&new).unwrap(), Some(d.now + 6));
    assert_eq!(
        store(&r).last_resume(&new).unwrap(),
        None,
        "the copy is not followed without the lock"
    );
    drop(lock);

    // Once the lock is free, the session's next prompt follows the copy.
    record_prompt_in_pane_at(
        r.path(),
        Some(NEW_ID),
        link("%7").as_deref(),
        LINEAGE,
        d.now + 7,
    );
    assert!(store(&r).last_resume(&new).unwrap().is_some());
}
