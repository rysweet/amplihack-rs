//! Issue #3981: a `profile switch` pin on a login that cannot serve is not
//! followed. The cycle measures and decides as if no pin were set and logs
//! one line naming the login and why; the pin file is never touched, so the
//! pin holds again once the login can serve.
//!
//! The real `run_cycle` runs on the `tests_swap` fixture, with `spare`
//! marked as a credit login (overflow tier 1). `profile switch spare` makes
//! it live and writes the pin. Issue #3997: a step's spend limit on `spare`
//! reaches the cycle as a one-time event, by the hand-off file a step writes
//! (`step_block::handoff`), which the next cycle's prelude reads and removes.
//! The usage source is a stub (`Ctx.measure`) that counts its calls and
//! moves onto plan login `work`, which has room; the held probe is a stub
//! that must never run. Every test injects the cycle's clock (`Ctx.now`)
//! through a static of its own, so parallel tests do not share it.
//!
//! Test (c), a pin with no event, is a guard. Test (b) continues test (a)
//! into the next cycle, which has no event and holds again.
//! `tests_issue_3981_live` continues (b) with an event on the live login the
//! pin then holds.

use super::super::control::on_overflow_line;
use super::super::cycle::{Ctx, CycleOutcome, Mode, run_cycle};
use super::super::decide::{Decision, Reading, Reason};
use super::super::log::msg;
use super::super::observe::{Measurement, Snap};
use super::super::overflow::Tag;
use super::super::pin::{self, PinState};
use super::super::settings;
use super::super::spend_blocks::SPEND_LIMIT;
use super::super::step_block::handoff;
use super::super::switch::{Switched, switch_live};
use super::super::tests_swap::{Env, env, ino_at, n};
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::config::{self, ReadMode};
use crate::commands::profile::auto_switch::kit::now;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::overflow::{OverflowEntry, overflow_names};
use crate::commands::profile::sign_in_end::Claude;
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};

/// Marks `spare` as a credit login and switches onto it, which pins it.
pub(super) fn pinned_on_credit_login(e: &Env) {
    config::update(&e.root, ReadMode::Editable, |c| {
        c.overflow.push(OverflowEntry::new(n("spare"), 1));
        Ok(())
    })
    .unwrap();
    match switch_live(&e.store, &e.home, &n("spare"), Claude::CacheOnly) {
        Ok(Ok(Switched::Moved { .. })) => {}
        other => panic!("switch spare failed: {other:?}"),
    }
    assert_eq!(pin::read(&e.rs), PinState::Pinned(n("spare")));
    assert_eq!(ino_at(&e.live()), Some(e.t), "spare's login is live");
}

/// A step's spend limit on `spare` at `at`, handed to the next cycle as a
/// one-time event.
pub(super) fn hand_on_event(e: &Env, at: i64) {
    assert!(handoff::hand_on(&e.rs, &n("spare"), at, None, SPEND_LIMIT));
}

/// Whether any hand-off file is waiting.
pub(super) fn handoffs_left(e: &Env) -> bool {
    !handoff::pending(&e.rs).is_empty()
}

/// The pin file's bytes and inode.
pub(super) fn pin_file(e: &Env) -> (Vec<u8>, u64) {
    let bytes = fs::read(&e.rs.pin).unwrap();
    (bytes, fs::metadata(&e.rs.pin).unwrap().ino())
}

pub(super) fn log(e: &Env) -> String {
    fs::read_to_string(&e.rs.log).unwrap_or_default()
}

fn on_overflow(e: &Env, at: i64) -> String {
    let l = e.rs.load_ledger().unwrap().unwrap_or_default();
    let tag = l.last_cycle.and_then(|c| c.overflow);
    on_overflow_line(
        &e.store,
        &e.rs,
        Some(&e.home),
        &overflow_names(&e.root),
        tag.as_deref(),
        &pin::read(&e.rs),
        at,
    )
}

pub(super) fn ctx(e: &Env, measure: super::super::cycle::MeasureFn, clock: fn() -> i64) -> Ctx {
    let s = settings::resolve(&super::super::TuneFlags::default(), None, &|_| None).unwrap();
    let mut c = Ctx::new(e.store.clone(), e.home.clone(), s);
    c.measure = Some(measure);
    c.probe_held = Some(never_probed);
    c.now = clock;
    c
}

/// A credit login is never probed by a held cycle (#3627).
fn never_probed(_: &Ctx, name: &ProfileName) -> Result<bool, ProfileError> {
    panic!("a held cycle probed {name}")
}

/// The decision with `spare` live and spent and plan login `work` with room:
/// move off the credit login onto `work`.
pub(super) fn move_to_work() -> Measurement {
    let at = now();
    Measurement {
        live: Reading::EXHAUSTED,
        others: vec![(
            n("work"),
            Reading::Measured {
                session: 10.0,
                week: 10.0,
            },
        )],
        decision: Decision::Swap {
            to: n("work"),
            reason: Reason::OverflowOut,
        },
        note: None,
        failed: 0,
        tag: Some(Tag::Out),
        key_spent: Vec::new(),
        next_plan_reset: None,
        unknown_plan: Vec::new(),
        key_held: Vec::new(),
        overflow_held: Vec::new(),
        measured_at: at,
        probed: None,
        fresh_lines: Vec::new(),
        seen: Default::default(),
    }
}

/// The line the cycle writes for a pin it does not follow for this
/// cycle's spend-limit event on `spare`.
fn ignored_line() -> String {
    let spare = n("spare");
    pin::not_followed_line(&spare, &spare, (SPEND_LIMIT, None))
}

static A_CLOCK: AtomicI64 = AtomicI64::new(0);
static A_MEASURED: AtomicUsize = AtomicUsize::new(0);

fn a_clock() -> i64 {
    A_CLOCK.load(Ordering::SeqCst)
}

fn a_measure(_: &Ctx, _: &Snap) -> Result<Measurement, ProfileError> {
    A_MEASURED.fetch_add(1, Ordering::SeqCst);
    Ok(move_to_work())
}

#[test]
fn a_pin_on_a_login_with_a_spend_limit_event_is_not_followed() {
    let e = env();
    pinned_on_credit_login(&e);
    let before = pin_file(&e);
    let t0 = now();
    A_CLOCK.store(t0, Ordering::SeqCst);
    hand_on_event(&e, t0);
    let mut c = ctx(&e, a_measure, a_clock);

    assert_eq!(
        run_cycle(&mut c, Mode::Watch).unwrap(),
        CycleOutcome::Swapped,
        "the cycle measures and moves while the pinned login has no room: {}",
        log(&e)
    );
    assert_eq!(A_MEASURED.load(Ordering::SeqCst), 1, "measured once");
    assert_eq!(ino_at(&e.live()), Some(e.l), "work's login is live");
    let log = log(&e);
    assert!(log.contains(&ignored_line()), "{log}");
    assert!(!log.contains("held by switch"), "{log}");
    assert_eq!(pin_file(&e), before, "the pin file is untouched");
    assert_eq!(pin::read(&e.rs), PinState::Pinned(n("spare")));
    assert!(!handoffs_left(&e), "the cycle removed the hand-off it read");
}

static B_CLOCK: AtomicI64 = AtomicI64::new(0);
static B_MEASURED: AtomicUsize = AtomicUsize::new(0);

fn b_clock() -> i64 {
    B_CLOCK.load(Ordering::SeqCst)
}

fn b_measure(_: &Ctx, _: &Snap) -> Result<Measurement, ProfileError> {
    B_MEASURED.fetch_add(1, Ordering::SeqCst);
    Ok(move_to_work())
}

#[test]
fn the_pin_holds_again_at_the_next_cycle_with_no_event() {
    let e = env();
    pinned_on_credit_login(&e);
    let before = pin_file(&e);
    let t0 = now();
    B_CLOCK.store(t0, Ordering::SeqCst);
    hand_on_event(&e, t0);
    let mut c = ctx(&e, b_measure, b_clock);
    assert_eq!(
        run_cycle(&mut c, Mode::Watch).unwrap(),
        CycleOutcome::Swapped,
        "{}",
        log(&e)
    );
    assert_eq!(ino_at(&e.live()), Some(e.l));

    // The event counted for the cycle that read it only: the next cycle,
    // at the same moment, follows the pin again.
    assert_eq!(
        run_cycle(&mut c, Mode::Watch).unwrap(),
        CycleOutcome::Held,
        "the pin holds again: {}",
        log(&e)
    );
    assert_eq!(
        B_MEASURED.load(Ordering::SeqCst),
        1,
        "no second measurement"
    );
    assert_eq!(ino_at(&e.live()), Some(e.l), "no move");
    assert_eq!(pin_file(&e), before, "the pin file is untouched");
    assert!(log(&e).contains(&msg::held(&n("spare"))), "{}", log(&e));
}

static C_CLOCK: AtomicI64 = AtomicI64::new(0);

fn c_clock() -> i64 {
    C_CLOCK.load(Ordering::SeqCst)
}

fn c_measure(_: &Ctx, _: &Snap) -> Result<Measurement, ProfileError> {
    panic!("a held cycle measured")
}

#[test]
fn a_pin_on_a_login_without_an_event_still_holds() {
    let e = env();
    pinned_on_credit_login(&e);
    let before = pin_file(&e);
    C_CLOCK.store(now(), Ordering::SeqCst);
    let mut c = ctx(&e, c_measure, c_clock);
    assert_eq!(run_cycle(&mut c, Mode::Watch).unwrap(), CycleOutcome::Held);
    assert_eq!(ino_at(&e.live()), Some(e.t), "no move");
    assert_eq!(pin_file(&e), before);
    assert!(log(&e).contains(&msg::held(&n("spare"))), "{}", log(&e));
    assert_eq!(on_overflow(&e, c_clock()), "yes (spare, held by switch)");
    let state = pin::read(&e.rs);
    let out = pin::unserving(
        &e.rs,
        &state,
        Some(&n("spare")),
        &BTreeMap::new(),
        c_clock(),
    );
    assert_eq!(
        pin::status_line(&state, Some(&n("spare")), &out).as_deref(),
        Some("hold: spare")
    );
}
