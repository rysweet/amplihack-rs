//! Issue #3790: `profile switch NAME` and NAME's sign-in end time.
//!
//! `work` is live in `~/.claude` and `spare` is parked, in a private home
//! and profile root (`tests_swap::env`). A stand-in `claude auth status`
//! (`StandIn`) writes `spare`'s end time to the real end-time cache, a
//! stand-in clock decides whether it has passed, and a stand-in usage probe
//! (`Ctx.switch_probe`) answers or fails and counts its runs. The ledger,
//! the pin, the default pointer, the usage history and the rotate log are
//! the real ones under the fixture root. Every test runs the real switch.
//! No real login or tool is read. Lines are matched on their start
//! (`switch::WARNED`), never on their full wording.

use super::cycle::Ctx;
use super::decide::Probed;
use super::settings;
use super::switch::{Switched, WARNED, switch_in};
use super::tests_issue_1870::rd;
use super::tests_revalidate_cause::log_of;
use super::tests_swap::{Env, env, n};
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::FakeExchange;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::pointer;
use crate::commands::profile::sign_in_end::{Place, read_all, utc};
use crate::commands::profile::tests_sign_in_end::StandIn;
use crate::commands::profile::usage_history::{self, Entry, Point, Writer};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;

const HOUR: i64 = 3600;

thread_local! {
    static NOW: Cell<i64> = const { Cell::new(0) };
    /// Whether the stand-in probe answers.
    static ANSWERS: Cell<bool> = const { Cell::new(true) };
    /// How many times the stand-in probe ran.
    static PROBES: Cell<usize> = const { Cell::new(0) };
}

fn now() -> i64 {
    NOW.with(Cell::get)
}

fn probe(_: &Ctx, name: &ProfileName) -> Probed {
    assert_eq!(name, &n("spare"), "only the asked login is probed");
    PROBES.with(|c| c.set(c.get() + 1));
    if ANSWERS.with(Cell::get) {
        rd(5.0, 40.0, None)
    } else {
        Probed::failed()
    }
}

fn probes() -> usize {
    PROBES.with(Cell::get)
}

/// The fixture, with `spare`'s end time `secs` from now in the end-time
/// cache as the stand-in `claude auth status` reported it.
fn setup(secs: i64, answers: bool) -> (Env, i64) {
    NOW.with(|c| c.set(chrono::Utc::now().timestamp()));
    ANSWERS.with(|c| c.set(answers));
    PROBES.with(|c| c.set(0));
    let e = env();
    let s = StandIn::new();
    let end = now() + secs;
    s.answer("spare", &utc(Some(end)));
    let logins = [(n("spare"), Place::Parked)];
    let (ends, unsaved) = read_all(&e.store, &e.home, &s.claude(), &logins, 1, false, now());
    assert_eq!((ends[0].end, unsaved), (Some(end), None));
    assert_eq!(s.count("spare"), 1);
    (e, end)
}

fn switch(e: &Env) -> Result<Switched, ProfileError> {
    switch_by(e, true)
}

/// The switch, with an atomic exchange that works or, with `exchange`
/// false, one that is absent, so the swap itself ends with an error.
fn switch_by(e: &Env, exchange: bool) -> Result<Switched, ProfileError> {
    let s = settings::resolve(&super::TuneFlags::default(), None, &|_| None).unwrap();
    assert_eq!(s.sign_in_end_margin, 2 * HOUR as u64);
    let mut ctx = Ctx::new(e.store.clone(), e.home.clone(), s);
    ctx.exchange = if exchange {
        FakeExchange::working()
    } else {
        FakeExchange::absent()
    };
    ctx.now = now;
    ctx.switch_probe = Some(probe);
    match switch_in(ctx, &n("spare")) {
        Ok(Ok(s)) => Ok(s),
        Ok(Err(f)) => panic!("unexpected partial failure: {}", f.what),
        Err(err) => Err(err),
    }
}

fn moved() -> Switched {
    Switched::Moved {
        from: n("work"),
        to: n("spare"),
    }
}

fn warnings(e: &Env) -> usize {
    let start = format!("{WARNED} profile spare ");
    log_of(e).lines().filter(|l| l.contains(&start)).count()
}

/// A usage-history reading of `spare` taken at `at`.
fn history_at(e: &Env, at: i64) {
    let dir = e.root.join(".auto-switch.d");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    let point = Point {
        s: Some(5),
        w: 40,
        w_reset: Some(now() + 86_400),
        s_reset: None,
        observed_at: None,
        no_session_limit: false,
        passive: false,
    };
    let entry = Entry {
        at,
        profiles: BTreeMap::from([("spare".to_string(), point)]),
        by: Some(Writer::Rotate),
        unknown: Vec::new(),
        spent: BTreeMap::new(),
    };
    usage_history::append_with(&e.root, &entry, now(), None).unwrap();
}

#[test]
fn a_passed_end_that_answers_its_probe_is_switched_to() {
    let (e, _) = setup(-3 * HOUR, true);
    assert_eq!(switch(&e).unwrap(), moved(), "{}", log_of(&e));
    assert_eq!(probes(), 1);
    assert_eq!(pointer::read(&e.root).unwrap(), Some(n("spare")));
    assert_eq!(warnings(&e), 0);
}

#[test]
fn a_passed_end_with_a_reading_after_it_is_switched_to_without_a_probe() {
    let (e, end) = setup(-3 * HOUR, false);
    history_at(&e, end + 60);
    assert_eq!(switch(&e).unwrap(), moved(), "{}", log_of(&e));
    assert_eq!(probes(), 0);
}

#[test]
fn a_passed_end_that_does_not_answer_exits_with_an_error_and_changes_nothing() {
    let (e, end) = setup(-3 * HOUR, false);
    // A reading from before the end time says nothing of the login now.
    history_at(&e, end - 60);
    let live_before = std::fs::read(e.live()).unwrap();
    let default_before = pointer::read(&e.root).unwrap();
    match switch(&e) {
        Err(ProfileError::RotateRefused(reason)) => {
            assert!(reason.contains("spare"), "{reason}");
        }
        other => panic!("expected an error, got {other:?}"),
    }
    assert_eq!(probes(), 1);
    assert_eq!(std::fs::read(e.live()).unwrap(), live_before);
    assert_eq!(pointer::read(&e.root).unwrap(), default_before);
    assert!(!e.rs.pin.exists(), "an error writes no pin");
}

#[test]
fn an_end_ahead_within_the_margin_warns_and_switches_without_a_probe() {
    let (e, _) = setup(30 * 60, false);
    assert_eq!(switch(&e).unwrap(), moved(), "{}", log_of(&e));
    assert_eq!(probes(), 0);
    assert_eq!(warnings(&e), 1, "{}", log_of(&e));
    assert!(e.rs.pin.exists(), "the switch holds rotation on spare");
}

#[test]
fn an_end_beyond_the_margin_switches_with_no_warning_and_no_probe() {
    let (e, _) = setup(3 * HOUR, false);
    assert_eq!(switch(&e).unwrap(), moved(), "{}", log_of(&e));
    assert_eq!((probes(), warnings(&e)), (0, 0));
}

#[test]
fn an_end_ahead_within_the_margin_whose_swap_ends_with_an_error_writes_no_warning() {
    let (e, _) = setup(30 * 60, false);
    let live_before = std::fs::read(e.live()).unwrap();
    let default_before = pointer::read(&e.root).unwrap();
    match switch_by(&e, false) {
        Err(ProfileError::RotateRefused(_)) => {}
        other => panic!("expected the swap to end with an error, got {other:?}"),
    }
    assert_eq!(warnings(&e), 0, "{}", log_of(&e));
    assert_eq!(std::fs::read(e.live()).unwrap(), live_before);
    assert_eq!(pointer::read(&e.root).unwrap(), default_before);
    assert!(!e.rs.pin.exists(), "an error writes no pin");
}
