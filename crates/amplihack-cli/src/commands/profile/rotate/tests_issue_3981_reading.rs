//! Issue #3981, "or its reading shows no room now": a pin is not followed
//! while the pinned login, or a different live login the pin would hold,
//! has a stored reading in `usage.json` with a window at 100% that has not
//! reset, even with no block in the ledger. This is the case of a login
//! used outside any amplihack step: no step writes a block for it, and a
//! held cycle never measures it, so only its stored reading can show that
//! it cannot serve.
//!
//! The cycle test reuses the fixture and stubs of `tests_issue_3981_cycle`.
//! It fails before this change: the gate read only the ledger, so the cycle
//! was held and the stub measurement panicked.

use super::super::cycle::{CycleOutcome, Mode, run_cycle};
use super::super::ledger::OverflowBlock;
use super::super::log::msg;
use super::super::observe::{Measurement, Snap};
use super::super::pin::{self, Gate, PinState};
use super::super::step_block::room::full_window;
use super::super::tests_swap::{Env, env, ino_at, n};
use super::tests_issue_3981_cycle::{
    SPAN, ctx, hand_on_block, log, move_to_work, pin_file, pinned_on_credit_login,
};
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::{
    ModelWeek, Reading, ReadingSource, State, Window, now,
};
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};

const HOUR: i64 = 3600;
const DAY: i64 = 24 * HOUR;

/// A status-line reading observed at `at` with the session at `session`%
/// resetting at `session_reset`, and the week at `week`% resetting in four
/// days.
fn reading(at: i64, session: f64, session_reset: i64, week: f64) -> Reading {
    Reading {
        five_hour: Some(Window {
            used_percentage: session,
            resets_at: session_reset,
        }),
        seven_day: Some(Window {
            used_percentage: week,
            resets_at: at + 4 * DAY,
        }),
        week_models: Vec::new(),
        observed_at: at,
        source: ReadingSource::Statusline,
    }
}

/// Stores `r` as `name`'s reading in `usage.json`.
fn store(e: &Env, name: &str, r: Reading) {
    let dir = e.root.join(".auto-switch.d");
    fs::create_dir_all(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    let state = State::new(&e.root).unwrap();
    let mut file = state.try_load_usage().unwrap();
    file.accounts.insert(name.to_string(), r);
    state.save_usage(&file).unwrap();
}

static R_CLOCK: AtomicI64 = AtomicI64::new(0);
static R_MEASURED: AtomicUsize = AtomicUsize::new(0);

fn r_clock() -> i64 {
    R_CLOCK.load(Ordering::SeqCst)
}

fn r_measure(_: &super::super::cycle::Ctx, _: &Snap) -> Result<Measurement, ProfileError> {
    R_MEASURED.fetch_add(1, Ordering::SeqCst);
    Ok(move_to_work())
}

#[test]
fn a_pinned_login_whose_reading_is_full_is_not_followed_without_a_ledger_block() {
    let e = env();
    pinned_on_credit_login(&e);
    let before = pin_file(&e);
    let t0 = now();
    R_CLOCK.store(t0, Ordering::SeqCst);
    let reset = t0 + 2 * HOUR;
    store(&e, "spare", reading(t0 - 600, 100.0, reset, 40.0));
    let ledger = e.rs.load_ledger().unwrap().unwrap_or_default();
    assert!(ledger.overflow_blocked.is_empty(), "no block in the ledger");

    let line = msg::pin_blocked(&n("spare"), reset, "session limit");
    let state = pin::read(&e.rs);
    let blocks = pin::blocks(&e.rs, &state, Some(&n("spare")), t0);
    assert_eq!(
        pin::gate(&state, Some(&n("spare")), &blocks, t0),
        Gate::Ignored(line.clone())
    );
    let mut c = ctx(&e, r_measure, r_clock);
    assert_eq!(
        run_cycle(&mut c, Mode::Watch).unwrap(),
        CycleOutcome::Swapped,
        "{}",
        log(&e)
    );
    assert_eq!(R_MEASURED.load(Ordering::SeqCst), 1, "the cycle measured");
    assert_eq!(ino_at(&e.live()), Some(e.l), "work's login is live");
    assert!(log(&e).contains(&line), "{}", log(&e));
    assert_eq!(pin_file(&e), before, "the pin file is untouched");
    let ledger = e.rs.load_ledger().unwrap().unwrap_or_default();
    assert!(
        !ledger.overflow_blocked.contains_key("spare"),
        "a reading writes no block"
    );
}

#[test]
fn a_full_reading_on_the_live_login_the_pin_holds_releases_the_pin() {
    let e = env();
    pinned_on_credit_login(&e);
    let t0 = now();
    let pinned = pin::read(&e.rs);
    let work = n("work");
    // `work` is live, as after a cycle moved there; no block anywhere.
    let reset = t0 + 3 * HOUR;
    store(&e, "work", reading(t0 - 60, 100.0, reset, 30.0));
    let blocks = pin::blocks(&e.rs, &pinned, Some(&work), t0);
    assert_eq!(
        pin::gate(&pinned, Some(&work), &blocks, t0),
        Gate::Ignored(pin::live_blocked_line(
            &n("spare"),
            &work,
            reset,
            "session limit"
        ))
    );
    // At the stated reset the pin holds again.
    let blocks = pin::blocks(&e.rs, &pinned, Some(&work), reset);
    assert_eq!(
        pin::gate(&pinned, Some(&work), &blocks, reset),
        Gate::Held(msg::held(&n("spare")))
    );
    // A newer reading with room ends it before the reset.
    store(&e, "work", reading(t0, 12.0, reset, 30.0));
    let blocks = pin::blocks(&e.rs, &pinned, Some(&work), t0);
    assert_eq!(
        pin::gate(&pinned, Some(&work), &blocks, t0),
        Gate::Held(msg::held(&n("spare")))
    );
    // A full reading on a login the pin does not hold changes nothing.
    store(&e, "other", reading(t0 - 60, 100.0, reset, 100.0));
    let blocks = pin::blocks(&e.rs, &pinned, Some(&n("spare")), t0);
    assert!(!blocks.contains_key("other"));
    assert_eq!(
        pin::gate(&pinned, Some(&n("spare")), &blocks, t0),
        Gate::Held(msg::held(&n("spare")))
    );
    // `rotate status` says the same.
    store(&e, "spare", reading(t0 - 60, 100.0, reset, 30.0));
    let blocks = pin::blocks(&e.rs, &pinned, Some(&n("spare")), t0);
    assert!(
        pin::status_line(&pinned, Some(&n("spare")), &blocks, t0)
            .unwrap()
            .starts_with("hold: spare (not followed while blocked until ")
    );
}

#[test]
fn a_ledger_block_is_kept_over_a_full_reading() {
    let e = env();
    pinned_on_credit_login(&e);
    let t0 = now();
    let until = hand_on_block(&e, t0);
    super::super::step_block::handoff::apply_pending(
        &e.rs,
        t0,
        &mut super::super::log::Sink::new(None, false, false),
    );
    store(&e, "spare", reading(t0 - 60, 100.0, t0 + 4 * HOUR, 30.0));
    let pinned = pin::read(&e.rs);
    let blocks = pin::blocks(&e.rs, &pinned, Some(&n("spare")), t0);
    assert_eq!(
        blocks["spare"].until, until,
        "the ledger's block, not the reading's"
    );
    assert_eq!(until, t0 + SPAN);
    // Once the ledger block ends, the reading still shows no room.
    let blocks = pin::blocks(&e.rs, &pinned, Some(&n("spare")), until);
    assert_eq!(blocks["spare"].until, t0 + 4 * HOUR);
}

#[test]
fn no_pin_and_an_unreadable_usage_file_add_nothing() {
    let e = env();
    let t0 = now();
    store(&e, "spare", reading(t0 - 60, 100.0, t0 + HOUR, 30.0));
    assert!(pin::blocks(&e.rs, &PinState::None, None, t0).is_empty());
    fs::write(e.root.join(".auto-switch.d/usage.json"), b"not json").unwrap();
    let pinned = PinState::Pinned(n("spare"));
    assert!(pin::blocks(&e.rs, &pinned, Some(&n("spare")), t0).is_empty());
    assert_eq!(
        pin::gate(&pinned, Some(&n("spare")), &BTreeMap::new(), t0),
        Gate::Held(msg::held(&n("spare")))
    );
}

fn kind(b: Option<OverflowBlock>) -> Option<(String, i64)> {
    b.map(|b| (b.kind.unwrap(), b.until))
}

#[test]
fn the_reading_rule() {
    let now = 1_800_000_000;
    let at = now - 600;
    let s = |pct: f64, reset: i64| kind(full_window(&reading(at, pct, reset, 20.0), now));
    // A full session with its reset ahead counts, until that reset.
    assert_eq!(
        s(100.0, now + HOUR),
        Some(("session_limit".into(), now + HOUR))
    );
    // Above 100 is clamped and counts too.
    assert_eq!(
        s(103.0, now + HOUR),
        Some(("session_limit".into(), now + HOUR))
    );
    // Below 100 is room; a reset at or before `now` has passed.
    assert_eq!(s(99.9, now + HOUR), None);
    assert_eq!(s(100.0, now), None);
    // A reset beyond the bounds rule is not a reading anybody trusts.
    assert_eq!(s(100.0, now + 9 * DAY), None);
    // A reading stamped after `now` is ignored.
    let late = reading(now + 60, 100.0, now + HOUR, 20.0);
    assert_eq!(kind(full_window(&late, now)), None);
    // A full week counts; with both full the later reset ends it.
    let week = reading(at, 100.0, now + HOUR, 100.0);
    assert_eq!(
        kind(full_window(&week, now)),
        Some(("week_limit".into(), at + 4 * DAY))
    );
    // A usage-limit failure's session was set from a message: only its week counts.
    let mut failed = reading(at, 100.0, now + HOUR, 20.0);
    failed.source = ReadingSource::UsageLimitFailure;
    assert_eq!(kind(full_window(&failed, now)), None);
    failed.seven_day.as_mut().unwrap().used_percentage = 100.0;
    assert_eq!(
        kind(full_window(&failed, now)),
        Some(("week_limit".into(), at + 4 * DAY))
    );
    // One model's week at 100% leaves the login free for the others.
    let mut model = reading(at, 10.0, now + HOUR, 20.0);
    model.week_models.push(ModelWeek {
        label: "opus".into(),
        used_percentage: 100.0,
        resets_at: Some(now + DAY),
        observed_at: at,
        login: None,
    });
    assert_eq!(kind(full_window(&model, now)), None);
}
