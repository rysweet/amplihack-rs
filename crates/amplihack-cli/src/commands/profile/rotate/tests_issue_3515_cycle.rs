//! Issues #3515 and #3997: a limit a step meets is handed to the rotator as
//! a one-time event in a file of its own, which the next cycle reads under
//! its lock, counts for that cycle only and removes.
//!
//! The cycle tests run the real `run_cycle` on the #1804 cycle fixture: a
//! private HOME and profile root under the test's temporary folder, a
//! stubbed process scan and the stand-in identity reader. The usage source
//! is a stand-in that hands fixed readings to the real decision. The step's
//! real writer (`note_limit`) hands on an event for the plan login `work`,
//! whose live reading was taken before the step met its limit.
//!
//! The unit tests call the rotator's read step directly on a private root.
//! They assert on what it returns, the ledger, the hand-off folder, which
//! login is live and the number of log lines. They pin no wording.

use super::super::cycle::{Ctx, CycleOutcome, MeasureFn, Mode, run_cycle};
use super::super::daemon::wake::{build, handed_on};
use super::super::decide::{Probed, Reading, Win, Windows};
use super::super::ledger::{RotateLedger, RotateState};
use super::super::log::Sink;
use super::super::measure::ProbeLabel;
use super::super::observe::{Measurement, Snap, decide_measured, live_name};
use super::super::spend_blocks::{SPEND_LIMIT, WEEK_LIMIT};
use super::super::step_block::{handoff, note_limit};
use super::super::tests_issue_1804_cycle::{CREDITS, CREDS, Fx, WORK, fx_credits, n};
use super::super::tests_swap::{ino_at, login, private};
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::{State, now};
use crate::commands::profile::name::ProfileName;
use crate::commands::recipe::run::limit_patterns::LimitKind;
use amplihack_utils::file_event::Woke;
use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

/// A second plan login, which the rotator moves to off `work`.
const OTHER: &str = "other";
/// When every window resets, from the cycle's start.
const RESET_IN: i64 = 4 * 3600;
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
            model_account: None,
            no_session_limit: false,
        },
        spend_limit: false,
        unknown: false,
        still_running: false,
        observed_at: None,
        carried: false,
        passive: false,
        text: false,
    }
}

fn below(session: f64) -> Probed {
    let reading = Reading::Measured {
        session,
        week: 40.0,
    };
    probed(reading, session, 40.0)
}

/// `work` live at 40%, read before the step met its limit, so only the
/// event moves the rotator off it; `other`, a plan login at the same
/// figures, so nothing moves without the event; the credit login with room.
fn work_at_40(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    assert_eq!(live_name(&snap.live), Some(&n(WORK)), "work is live");
    let earlier = Probed {
        observed_at: Some(now() - 600),
        ..below(40.0)
    };
    let others = vec![(n(OTHER), below(40.0)), (n(CREDITS), below(10.0))];
    decide_measured(ctx, snap, earlier, others, now())
}

/// The #1804 fixture with the plan login `other` added; `work` is live.
fn work_live() -> (Fx, Ctx) {
    let f = fx_credits();
    f.store.add(&n(OTHER)).unwrap();
    let account = serde_json::json!({"oauthAccount": {
        "accountUuid": "u-other", "emailAddress": "other@example.com"}});
    private(
        &f.root.join(OTHER).join(".claude.json"),
        &account.to_string(),
    );
    login(&f.root.join(OTHER).join(CREDS));
    let mut c = f.ctx(|_| panic!("no login check for a plan login"));
    c.reread = Some(confirm);
    (f, c)
}

/// The fresh reading that confirms a plan target before the move: as read.
fn confirm(_: &Ctx, _: &ProfileName, _: Duration) -> (Probed, Option<ProbeLabel>) {
    (below(40.0), None)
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

#[test]
fn without_an_event_the_cycle_stays_on_work() {
    // The control for the next test: the readings alone do not move it.
    let (f, mut c) = work_live();
    let before = f.home_login();
    let (got, log) = run(&f, &mut c, work_at_40);
    assert!(
        !matches!(got, Ok(CycleOutcome::Swapped)),
        "{got:?}: {log:?}"
    );
    assert_eq!(f.home_login(), before, "work stays live: {log:?}");
}

#[test]
fn a_step_written_while_the_lock_is_held_is_read_and_the_rotator_moves_off() {
    let (f, mut c) = work_live();
    let other = ino_at(&f.root.join(OTHER).join(CREDS));
    // The step neither waits for nor takes the lock.
    let state = State::new(&f.root).unwrap();
    let held = state
        .try_lock(Duration::from_secs(1))
        .unwrap()
        .expect("the test takes the lock first");
    let ledger_before = fs::read(&f.rs.ledger).unwrap();
    let started = Instant::now();
    note_limit(&f.root, &n(WORK), now(), None, LimitKind::Spend);
    assert!(started.elapsed() < Duration::from_secs(5), "no lock wait");
    assert_eq!(fs::read(&f.rs.ledger).unwrap(), ledger_before);
    assert_eq!(handoff::pending(&f.rs).len(), 1, "one hand-off waits");
    drop(held);
    let (got, log) = run(&f, &mut c, work_at_40);
    assert!(
        handoff::pending(&f.rs).is_empty(),
        "the hand-off is removed"
    );
    assert!(matches!(got, Ok(CycleOutcome::Swapped)), "{got:?}: {log:?}");
    assert_eq!(f.home_login(), other, "other is live: {log:?}");
}

// --- the read step on a private root --------------------------------------------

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

fn apply(r: &Root) -> handoff::Events {
    let mut out = Sink::new(None, false, true);
    handoff::apply_pending(&r.rs, NOW + 1, &mut out)
}

#[test]
fn an_event_is_returned_once_and_its_file_removed_without_a_ledger_write() {
    let r = root();
    assert!(handoff::hand_on(
        &r.rs,
        &n("login-bf"),
        NOW,
        Some(NOW + DAY),
        SPEND_LIMIT
    ));
    let before = fs::read(&r.rs.ledger).unwrap();
    let events = apply(&r);
    assert_eq!(events.get(&n("login-bf")).copied(), Some(SPEND_LIMIT));
    assert_eq!(events.len(), 1);
    assert!(handoff::pending(&r.rs).is_empty());
    assert_eq!(fs::read(&r.rs.ledger).unwrap(), before);
    assert!(apply(&r).is_empty(), "read once only");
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
    assert!(apply(&r).is_empty());
    assert!(handoff::pending(&r.rs).is_empty());
    assert_eq!(fs::read(&target).unwrap(), b"original");
    assert_eq!(fs::read(&r.rs.ledger).unwrap(), before);
}

#[test]
fn an_unreadable_ledger_still_counts_the_event_and_is_left_alone() {
    let r = root();
    assert!(handoff::hand_on(
        &r.rs,
        &n("login-bf"),
        NOW,
        Some(NOW + DAY),
        SPEND_LIMIT
    ));
    fs::write(&r.rs.ledger, b"{ not json").unwrap();
    let events = apply(&r);
    assert!(events.contains_key(&n("login-bf")));
    assert!(handoff::pending(&r.rs).is_empty());
    assert_eq!(fs::read(&r.rs.ledger).unwrap(), b"{ not json");
}

#[test]
fn two_events_for_one_login_count_once_with_the_later_kind() {
    let r = root();
    let login = n("login-bf");
    assert!(handoff::hand_on(&r.rs, &login, NOW, None, SPEND_LIMIT));
    assert!(handoff::hand_on(&r.rs, &login, NOW + 1, None, WEEK_LIMIT));
    let events = apply(&r);
    assert_eq!(events.len(), 1);
    assert_eq!(events.get(&login).copied(), Some(WEEK_LIMIT));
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
        handoff::hand_on(&rs, &n("login-bf"), NOW, Some(NOW + DAY), SPEND_LIMIT)
    });
    let started = Instant::now();
    let woke = waiter.wait(started + Duration::from_secs(30));
    assert!(step.join().unwrap(), "the hand-off is written");
    assert!(matches!(woke, Ok(Woke::File(1))), "{woke:?}");
    assert!(started.elapsed() < Duration::from_secs(30));
    assert!(handed_on(&none, &r.rs), "a new hand-off starts a cycle");
    // A hand-off the last cycle began with does not start another.
    let seen = handoff::pending(&r.rs);
    assert!(!handed_on(&seen, &r.rs));
}
