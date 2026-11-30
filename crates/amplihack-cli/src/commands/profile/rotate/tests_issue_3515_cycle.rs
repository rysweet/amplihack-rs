//! Issue #3515: a limit block a step cannot store while the rotator holds
//! the state lock is handed to the rotator, which applies it under the lock
//! at its next cycle by the rules the step uses.
//!
//! The cycle tests run the real `run_cycle` on the #1804 cycle fixture: a
//! private HOME and profile root under the test's temporary folder, a
//! stubbed process scan and the stand-in identity reader. The test takes
//! the rotate state lock itself, as a cycle in a swap would, and the step's
//! real writer (`note_limit_block`) then waits its full `CLEAR_LOCK_WAIT`
//! for it, as it does in use. The usage source is a stand-in that hands
//! fixed readings to the real decision.
//!
//! The unit tests call the rotator's apply step directly on a private root.
//! They assert on the ledger, the hand-off folder, which login is live and
//! the number of log lines. They pin no wording.

use super::super::cycle::{Ctx, CycleOutcome, MeasureFn, Mode, run_cycle};
use super::super::daemon::wake::{build, handed_on};
use super::super::decide::{Probed, Reading, Win, Windows};
use super::super::ledger::{MAX_BLOCKS, OverflowBlock, RotateLedger, RotateState, SPEND_LIMIT};
use super::super::log::Sink;
use super::super::observe::{Measurement, Snap, decide_measured, live_name};
use super::super::step_block::{handoff, note_limit_block};
use super::super::swap::{Source, swap};
use super::super::tests_issue_1804_cycle::{CREDITS, CREDS, Fx, WORK, fx_credits, n};
use super::super::tests_swap::{ino_at, login, private};
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::{State, now};
use crate::commands::recipe::run::limit_patterns::LimitKind;
use amplihack_utils::file_event::Woke;
use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

/// Tier 1 of the overflow order, a credit login, live in every cycle test.
const TIER1: &str = "first-credits";
/// When every window resets, from the cycle's start.
const RESET_IN: i64 = 4 * 3600;
/// How long before the cycle tier 1 was made live.
const LIVE_FOR: i64 = 2 * 3600;
const DAY: i64 = 86_400;

fn probed(reading: Reading, session: f64, week: f64) -> Probed {
    let reset = Some(now() + RESET_IN);
    Probed {
        reading,
        windows: Windows {
            session: Some(Win {
                used: session,
                resets_at: reset,
            }),
            week: Some(Win {
                used: week,
                resets_at: reset,
            }),
            week_models: Vec::new(),
            no_session_limit: false,
        },
        spend_limit: false,
        unknown: false,
        still_running: false,
        observed_at: None,
        carried: false,
        passive: false,
    }
}

fn below(session: f64) -> Probed {
    let reading = Reading::Measured {
        session,
        week: 40.0,
    };
    probed(reading, session, 40.0)
}

/// Tier 1 live at 40%, so only a block moves the rotator off it; `work`
/// out of room and the tier 2 credit login with room.
fn tier1_at_40(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    assert_eq!(live_name(&snap.live), Some(&n(TIER1)), "tier 1 is live");
    let others = vec![
        (n(WORK), probed(Reading::EXHAUSTED, 100.0, 100.0)),
        (n(CREDITS), below(10.0)),
    ];
    decide_measured(ctx, snap, below(40.0), others, now())
}

/// The #1804 fixture with tier 1 added, `overflow=<tier 1>:1,<credits>:2`,
/// and made live [`LIVE_FOR`] ago by the real swap off `work`.
fn tier1_live() -> (Fx, Ctx) {
    let f = fx_credits();
    f.store.add(&n(TIER1)).unwrap();
    let account = serde_json::json!({"oauthAccount": {
        "accountUuid": "u-first", "emailAddress": "first@example.com"}});
    private(
        &f.root.join(TIER1).join(".claude.json"),
        &account.to_string(),
    );
    login(&f.root.join(TIER1).join(CREDS));
    private(
        &f.root.join(".auto-switch"),
        &format!("enabled=off\noverflow={TIER1}:1,{CREDITS}:2\n"),
    );
    let c = f.ctx(|_| panic!("no login check for a credit profile"));
    swap(
        &f.store,
        &f.rs,
        &c.home,
        Source::Profile(n(WORK)),
        &n(TIER1),
        now() - LIVE_FOR,
    )
    .unwrap();
    (f, c)
}

fn run(
    f: &Fx,
    c: &mut Ctx,
    measure: MeasureFn,
) -> (Result<CycleOutcome, ProfileError>, Vec<String>) {
    c.measure = Some(measure);
    c.settings.overflow_wait = 300;
    let got = run_cycle(c, Mode::Watch);
    (got, f.logged())
}

fn ledger(rs: &RotateState) -> RotateLedger {
    rs.load_ledger().unwrap().expect("a ledger")
}

/// The step meets a spend limit on tier 1 while the test holds the lock.
/// Returns once the step has given up on the lock, as it does in use.
fn step_while_locked(f: &Fx, until: Option<i64>) {
    let state = State::new(&f.root).unwrap();
    let held = state
        .try_lock(Duration::from_secs(1))
        .unwrap()
        .expect("the test takes the lock first");
    let lines = f.logged().len();
    note_limit_block(&f.root, &n(TIER1), now(), until, LimitKind::Spend);
    assert_eq!(
        f.logged().len(),
        lines,
        "a handed-on block writes no log line"
    );
    assert_eq!(handoff::pending(&f.rs).len(), 1, "one hand-off waits");
    drop(held);
}

#[test]
fn without_a_block_the_cycle_stays_on_tier1() {
    // The control for the next test: the readings alone do not move it.
    let (f, mut c) = tier1_live();
    let before = f.home_login();
    let (got, log) = run(&f, &mut c, tier1_at_40);
    assert!(
        !matches!(got, Ok(CycleOutcome::Swapped)),
        "{got:?}: {log:?}"
    );
    assert_eq!(f.home_login(), before, "tier 1 stays live: {log:?}");
}

#[test]
fn a_block_handed_on_under_the_lock_is_applied_and_the_rotator_moves_off() {
    let (f, mut c) = tier1_live();
    let tier2 = ino_at(&f.root.join(CREDITS).join(CREDS));
    step_while_locked(&f, None);
    assert!(!ledger(&f.rs).overflow_blocked.contains_key(TIER1));
    let (got, log) = run(&f, &mut c, tier1_at_40);
    let block = ledger(&f.rs).overflow_blocked.get(TIER1).cloned();
    assert_eq!(
        block.map(|b| b.reason),
        Some(SPEND_LIMIT.to_string()),
        "{log:?}"
    );
    assert!(
        handoff::pending(&f.rs).is_empty(),
        "the hand-off is removed"
    );
    assert!(matches!(got, Ok(CycleOutcome::Swapped)), "{got:?}: {log:?}");
    assert_eq!(f.home_login(), tier2, "tier 2 is live: {log:?}");
}

#[test]
fn a_handed_on_block_leaves_a_longer_existing_block_unchanged() {
    let (f, mut c) = tier1_live();
    let mut l = ledger(&f.rs);
    let longer = OverflowBlock::spend_limit_until(now() - 60, now() + 20 * DAY);
    l.overflow_blocked.insert(TIER1.into(), longer.clone());
    f.rs.save_ledger(&l).unwrap();
    step_while_locked(&f, Some(now() + DAY));
    let (got, log) = run(&f, &mut c, tier1_at_40);
    let kept = ledger(&f.rs).overflow_blocked.get(TIER1).cloned();
    assert_eq!(kept, Some(longer), "{got:?}: {log:?}");
    assert!(
        handoff::pending(&f.rs).is_empty(),
        "the hand-off is removed"
    );
}

// --- the apply step on a private root ------------------------------------------

const NOW: i64 = 1_760_000_000;

struct Root {
    _tmp: tempfile::TempDir,
    rs: RotateState,
}

fn root() -> Root {
    let tmp = tempfile::tempdir().unwrap();
    fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let rs = RotateState::new(tmp.path());
    rs.ensure().unwrap();
    rs.save_ledger(&RotateLedger::default()).unwrap();
    Root { _tmp: tmp, rs }
}

fn apply(r: &Root) {
    let mut out = Sink::new(None, false, true);
    handoff::apply_pending(&r.rs, NOW + 1, &mut out);
}

#[test]
fn a_full_ledger_drops_the_hand_off_and_still_loads() {
    let r = root();
    let mut l = ledger(&r.rs);
    for i in 0..MAX_BLOCKS {
        let b = OverflowBlock::spend_limit_until(NOW, NOW + 7 * DAY);
        l.overflow_blocked.insert(format!("other-{i:03}"), b);
    }
    r.rs.save_ledger(&l).unwrap();
    assert!(handoff::hand_on(
        &r.rs,
        &n("login-bf"),
        NOW,
        NOW + DAY,
        LimitKind::Spend
    ));
    apply(&r);
    let l = ledger(&r.rs);
    assert_eq!(l.overflow_blocked.len(), MAX_BLOCKS);
    assert!(!l.overflow_blocked.contains_key("login-bf"));
    assert!(handoff::pending(&r.rs).is_empty());
}

#[test]
fn a_malformed_or_symlinked_hand_off_is_removed_and_never_followed() {
    let r = root();
    handoff::ensure(&r.rs).unwrap();
    let dir = handoff::dir(&r.rs);
    fs::write(dir.join("login-bf.1.2.json"), b"{ not json").unwrap();
    fs::set_permissions(
        dir.join("login-bf.1.2.json"),
        fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    let target = r._tmp.path().join("elsewhere.json");
    fs::write(&target, b"original").unwrap();
    std::os::unix::fs::symlink(&target, dir.join("login-bf.3.4.json")).unwrap();
    let before = fs::read(&r.rs.ledger).unwrap();
    apply(&r);
    assert!(handoff::pending(&r.rs).is_empty());
    assert_eq!(fs::read(&target).unwrap(), b"original");
    assert_eq!(fs::read(&r.rs.ledger).unwrap(), before);
}

#[test]
fn an_unreadable_ledger_leaves_the_hand_off_waiting() {
    let r = root();
    assert!(handoff::hand_on(
        &r.rs,
        &n("login-bf"),
        NOW,
        NOW + DAY,
        LimitKind::Spend
    ));
    fs::write(&r.rs.ledger, b"{ not json").unwrap();
    apply(&r);
    assert_eq!(handoff::pending(&r.rs).len(), 1);
    assert_eq!(fs::read(&r.rs.ledger).unwrap(), b"{ not json");
}

#[test]
fn two_hand_offs_for_one_login_store_the_earlier_one() {
    let r = root();
    let login = n("login-bf");
    assert!(handoff::hand_on(
        &r.rs,
        &login,
        NOW,
        NOW + DAY,
        LimitKind::Spend
    ));
    assert!(handoff::hand_on(
        &r.rs,
        &login,
        NOW + 1,
        NOW + 2 * DAY,
        LimitKind::Spend
    ));
    apply(&r);
    let got = ledger(&r.rs).overflow_blocked.get("login-bf").cloned();
    let first = OverflowBlock {
        kind: Some(SPEND_LIMIT.into()),
        ..OverflowBlock::spend_limit_until(NOW, NOW + DAY)
    };
    assert_eq!(got, Some(first));
    assert!(handoff::pending(&r.rs).is_empty());
}

#[test]
fn a_hand_off_whose_end_has_passed_is_dropped() {
    let r = root();
    assert!(handoff::hand_on(
        &r.rs,
        &n("login-bf"),
        NOW - 10,
        NOW,
        LimitKind::Spend
    ));
    apply(&r);
    assert!(ledger(&r.rs).overflow_blocked.is_empty());
    assert!(handoff::pending(&r.rs).is_empty());
}

// --- the watch loop's intake ---------------------------------------------------

#[test]
fn a_hand_off_wakes_a_waiting_rotator_once() {
    let r = root();
    let (interrupt, _keep) = UnixStream::pair().unwrap();
    let mut waiter = build(&r.rs, &interrupt).expect("the intake builds");
    let none = BTreeSet::new();
    assert!(!handed_on(&none, &r.rs));
    let at = r.rs.root.clone();
    let step = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        let rs = RotateState::new(&at);
        handoff::hand_on(&rs, &n("login-bf"), NOW, NOW + DAY, LimitKind::Spend)
    });
    let started = Instant::now();
    let woke = waiter.wait(started + Duration::from_secs(30));
    assert!(step.join().unwrap(), "the hand-off is written");
    assert!(matches!(woke, Ok(Woke::File(1))), "{woke:?}");
    assert!(started.elapsed() < Duration::from_secs(30));
    assert!(handed_on(&none, &r.rs), "a new hand-off starts a cycle");
    // A hand-off the last cycle began with, and could not apply, does not
    // start another.
    let seen = handoff::pending(&r.rs);
    assert!(!handed_on(&seen, &r.rs));
}
