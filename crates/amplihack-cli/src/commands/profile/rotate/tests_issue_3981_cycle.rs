//! Issue #3981: a `profile switch` pin on a login with a standing block in
//! the ledger is not followed until the block ends. The cycle measures and
//! decides as if no pin were set and logs one line with the block's kind
//! and end; the pin file is never touched, so the pin holds again once the
//! block has ended.
//!
//! The real `run_cycle` runs on the `tests_swap` fixture, with `spare`
//! marked as a credit login (overflow tier 1). `profile switch spare` makes
//! it live and writes the pin. The spend-limit block reaches the ledger by
//! the hand-off path a step uses when the rotator holds the lock
//! (`step_block::handoff`), which the next cycle's prelude applies. The
//! usage source is a stub (`Ctx.measure`) that counts its calls and moves
//! onto plan login `work`, which has room; the held probe is a stub that
//! must never run. Every test injects the cycle's clock (`Ctx.now`) through
//! a static of its own, so parallel tests do not share it.
//!
//! Test (c), a pin with no block, is a guard: it passes before the fix too.
//! Test (b) continues test (a) past the block's end, so it fails before the
//! fix at the first cycle. `tests_issue_3981_live` continues (b) with a
//! block on the live login the pin then holds.

use super::super::control::on_overflow_line;
use super::super::cycle::{Ctx, CycleOutcome, Mode, run_cycle};
use super::super::decide::target_msg::utc_minute;
use super::super::decide::{Decision, Reading, Reason};
use super::super::log::{Sink, msg};
use super::super::observe::{Measurement, Snap};
use super::super::overflow::Tag;
use super::super::pin::{self, Gate, PinState};
use super::super::settings;
use super::super::step_block::handoff;
use super::super::switch::{Switched, switch_live};
use super::super::tests_swap::{Env, env, ino_at, n};
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::config::{self, ReadMode};
use crate::commands::profile::auto_switch::kit::now;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::overflow::{OverflowEntry, overflow_names};
use crate::commands::profile::sign_in_end::Claude;
use crate::commands::recipe::run::limit_patterns::LimitKind;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};

/// How long the recorded block lasts: the 40 minutes of the report.
pub(super) const SPAN: i64 = 40 * 60;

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

/// A step's spend-limit block on `spare` from `at` to `at + SPAN`, handed to
/// the rotator. Returns the block's end.
pub(super) fn hand_on_block(e: &Env, at: i64) -> i64 {
    let until = at + SPAN;
    assert!(handoff::hand_on(
        &e.rs,
        &n("spare"),
        at,
        until,
        LimitKind::Spend
    ));
    until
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
        new_blocks: Vec::new(),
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

/// The line the cycle writes for a pin it does not follow.
fn ignored_line(until: i64) -> String {
    format!(
        "skip: pin on spare not followed: blocked until {} (spend limit); ignored until then",
        utc_minute(until)
    )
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
fn a_pin_on_a_login_with_a_standing_spend_block_is_not_followed() {
    let e = env();
    pinned_on_credit_login(&e);
    let before = pin_file(&e);
    let t0 = now();
    A_CLOCK.store(t0, Ordering::SeqCst);
    let until = hand_on_block(&e, t0);
    let mut c = ctx(&e, a_measure, a_clock);

    assert_eq!(
        run_cycle(&mut c, Mode::Watch).unwrap(),
        CycleOutcome::Swapped,
        "the cycle measures and moves while the pinned login is blocked: {}",
        log(&e)
    );
    assert_eq!(A_MEASURED.load(Ordering::SeqCst), 1, "measured once");
    assert_eq!(ino_at(&e.live()), Some(e.l), "work's login is live");
    let log = log(&e);
    assert!(log.contains(&ignored_line(until)), "{log}");
    assert!(!log.contains("held by switch"), "{log}");
    assert_eq!(pin_file(&e), before, "the pin file is untouched");
    assert_eq!(pin::read(&e.rs), PinState::Pinned(n("spare")));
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
fn the_pin_holds_again_once_the_block_has_ended() {
    let e = env();
    pinned_on_credit_login(&e);
    let before = pin_file(&e);
    let t0 = now();
    B_CLOCK.store(t0, Ordering::SeqCst);
    let until = hand_on_block(&e, t0);
    let mut c = ctx(&e, b_measure, b_clock);
    assert_eq!(
        run_cycle(&mut c, Mode::Watch).unwrap(),
        CycleOutcome::Swapped,
        "{}",
        log(&e)
    );
    assert_eq!(ino_at(&e.live()), Some(e.l));

    // The block ends exactly at its recorded end.
    B_CLOCK.store(until, Ordering::SeqCst);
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
fn a_pin_on_a_login_without_a_block_still_holds() {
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
    let blocks = pin::blocks(&e.rs, &pin::read(&e.rs), Some(&n("spare")), c_clock());
    assert_eq!(
        pin::status_line(&pin::read(&e.rs), Some(&n("spare")), &blocks, c_clock()).as_deref(),
        Some("hold: spare")
    );
}

static D_CLOCK: AtomicI64 = AtomicI64::new(0);
static D_MEASURED: AtomicUsize = AtomicUsize::new(0);

fn d_clock() -> i64 {
    D_CLOCK.load(Ordering::SeqCst)
}

fn d_measure(_: &Ctx, _: &Snap) -> Result<Measurement, ProfileError> {
    D_MEASURED.fetch_add(1, Ordering::SeqCst);
    Ok(move_to_work())
}

#[test]
fn dry_run_and_status_agree_with_the_cycle_while_the_pinned_login_is_blocked() {
    let e = env();
    pinned_on_credit_login(&e);
    let before = pin_file(&e);
    let t0 = now();
    D_CLOCK.store(t0, Ordering::SeqCst);
    let until = hand_on_block(&e, t0);
    // What the next cycle's prelude does with the hand-off.
    handoff::apply_pending(&e.rs, t0, &mut Sink::new(None, false, false));
    let blocks = pin::blocks(&e.rs, &pin::read(&e.rs), Some(&n("spare")), d_clock());
    assert!(blocks.contains_key("spare"), "the block is in the ledger");

    // `--dry-run` writes the gate's line verbatim, then previews the move.
    let state = pin::read(&e.rs);
    assert_eq!(
        pin::gate(&state, Some(&n("spare")), &blocks, d_clock()),
        Gate::Ignored(ignored_line(until))
    );
    let ledger_before = fs::read(&e.rs.ledger).unwrap();
    let mut c = ctx(&e, d_measure, d_clock);
    assert_eq!(
        run_cycle(&mut c, Mode::DryRun).unwrap(),
        CycleOutcome::Swapped,
        "the dry run would move, not stay"
    );
    assert_eq!(D_MEASURED.load(Ordering::SeqCst), 1, "the dry run measured");
    assert_eq!(ino_at(&e.live()), Some(e.t), "a dry run moves nothing");
    assert_eq!(fs::read(&e.rs.ledger).unwrap(), ledger_before);
    assert_eq!(pin_file(&e), before);

    // Status does not say the host is held while the pin is not followed.
    let on = on_overflow(&e, d_clock());
    assert!(!on.contains("held by switch"), "{on}");
    let hold = pin::status_line(&state, Some(&n("spare")), &blocks, d_clock()).unwrap();
    assert_eq!(
        hold,
        format!(
            "hold: spare (not followed while blocked until {})",
            utc_minute(until)
        )
    );
    // At the block's end both say held again.
    assert_eq!(on_overflow(&e, until), "yes (spare, held by switch)");
    assert_eq!(
        pin::status_line(&state, Some(&n("spare")), &blocks, until).as_deref(),
        Some("hold: spare")
    );
}
