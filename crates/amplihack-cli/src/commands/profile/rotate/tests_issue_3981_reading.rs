//! Issue #3981, "or its reading shows no room now": a pin is not followed
//! while the pinned login, or a different live login the pin would hold,
//! has a stored reading in `usage.json` with a window at 100% that has not
//! reset, with no limit event this cycle. This is the case of a login used
//! outside any amplihack step: no step hands on an event for it, and a held
//! cycle never measures it, so only its stored reading can show that it
//! cannot serve.
//!
//! The cycle tests reuse the fixture and stubs of `tests_issue_3981_cycle`.

use super::super::cycle::{CycleOutcome, Mode, run_cycle};
use super::super::log::msg;
use super::super::observe::{Measurement, Snap};
use super::super::pin::{self, Gate, PinState};
use super::super::spend_blocks::{SESSION_LIMIT, SPEND_LIMIT, WEEK_LIMIT};
use super::super::step_block::room::full_window;
use super::super::tests_swap::{Env, env, ino_at, n};
use super::tests_issue_3981_cycle::{ctx, log, move_to_work, pin_file, pinned_on_credit_login};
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
fn a_pinned_login_whose_reading_is_full_is_not_followed_without_an_event() {
    let e = env();
    pinned_on_credit_login(&e);
    let before = pin_file(&e);
    let t0 = now();
    R_CLOCK.store(t0, Ordering::SeqCst);
    let reset = t0 + 2 * HOUR;
    store(&e, "spare", reading(t0 - 600, 100.0, reset, 40.0));

    let spare = n("spare");
    let line = pin::not_followed_line(&spare, &spare, (SESSION_LIMIT, Some(reset)));
    let state = pin::read(&e.rs);
    let out = pin::unserving(&e.rs, &state, Some(&spare), &BTreeMap::new(), t0);
    assert_eq!(
        pin::gate(&state, Some(&spare), &out),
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
}

#[test]
fn a_full_reading_on_the_live_login_the_pin_holds_releases_the_pin() {
    let e = env();
    pinned_on_credit_login(&e);
    let t0 = now();
    let pinned = pin::read(&e.rs);
    let (spare, work) = (n("spare"), n("work"));
    let none = BTreeMap::new();
    // `work` is live, as after a cycle moved there; no event this cycle.
    let reset = t0 + 3 * HOUR;
    store(&e, "work", reading(t0 - 60, 100.0, reset, 30.0));
    let out = pin::unserving(&e.rs, &pinned, Some(&work), &none, t0);
    assert_eq!(
        pin::gate(&pinned, Some(&work), &out),
        Gate::Ignored(pin::not_followed_line(
            &spare,
            &work,
            (SESSION_LIMIT, Some(reset))
        ))
    );
    // At the stated reset the pin holds again.
    let out = pin::unserving(&e.rs, &pinned, Some(&work), &none, reset);
    assert_eq!(
        pin::gate(&pinned, Some(&work), &out),
        Gate::Held(msg::held(&spare))
    );
    // A newer reading with room ends it before the reset.
    store(&e, "work", reading(t0, 12.0, reset, 30.0));
    let out = pin::unserving(&e.rs, &pinned, Some(&work), &none, t0);
    assert_eq!(
        pin::gate(&pinned, Some(&work), &out),
        Gate::Held(msg::held(&spare))
    );
    // A full reading on a login the pin does not hold changes nothing.
    store(&e, "other", reading(t0 - 60, 100.0, reset, 100.0));
    let out = pin::unserving(&e.rs, &pinned, Some(&spare), &none, t0);
    assert!(!out.contains_key(&n("other")));
    assert_eq!(
        pin::gate(&pinned, Some(&spare), &out),
        Gate::Held(msg::held(&spare))
    );
    // `rotate status` says the same.
    store(&e, "spare", reading(t0 - 60, 100.0, reset, 30.0));
    let out = pin::unserving(&e.rs, &pinned, Some(&spare), &none, t0);
    assert!(
        pin::status_line(&pinned, Some(&spare), &out)
            .unwrap()
            .starts_with("hold: spare (not followed while it has no room")
    );
}

#[test]
fn an_event_this_cycle_is_named_over_a_full_reading() {
    let e = env();
    pinned_on_credit_login(&e);
    let t0 = now();
    store(&e, "spare", reading(t0 - 60, 100.0, t0 + 4 * HOUR, 30.0));
    let pinned = pin::read(&e.rs);
    let spare = n("spare");
    let limited = BTreeMap::from([(spare.clone(), SPEND_LIMIT)]);
    let out = pin::unserving(&e.rs, &pinned, Some(&spare), &limited, t0);
    assert_eq!(
        out[&spare],
        (SPEND_LIMIT, None),
        "the event, not the reading"
    );
    // With no event, the reading still shows no room.
    let out = pin::unserving(&e.rs, &pinned, Some(&spare), &BTreeMap::new(), t0);
    assert_eq!(out[&spare], (SESSION_LIMIT, Some(t0 + 4 * HOUR)));
}

#[test]
fn no_pin_and_an_unreadable_usage_file_add_nothing() {
    let e = env();
    let t0 = now();
    let none = BTreeMap::new();
    store(&e, "spare", reading(t0 - 60, 100.0, t0 + HOUR, 30.0));
    assert!(pin::unserving(&e.rs, &PinState::None, None, &none, t0).is_empty());
    fs::write(e.root.join(".auto-switch.d/usage.json"), b"not json").unwrap();
    let pinned = PinState::Pinned(n("spare"));
    assert!(pin::unserving(&e.rs, &pinned, Some(&n("spare")), &none, t0).is_empty());
    assert_eq!(
        pin::gate(&pinned, Some(&n("spare")), &BTreeMap::new()),
        Gate::Held(msg::held(&n("spare")))
    );
}

static D_CLOCK: AtomicI64 = AtomicI64::new(0);
static D_MEASURED: AtomicUsize = AtomicUsize::new(0);

fn d_clock() -> i64 {
    D_CLOCK.load(Ordering::SeqCst)
}

fn d_measure(_: &super::super::cycle::Ctx, _: &Snap) -> Result<Measurement, ProfileError> {
    D_MEASURED.fetch_add(1, Ordering::SeqCst);
    Ok(move_to_work())
}

#[test]
fn dry_run_and_status_agree_with_the_cycle_while_the_pinned_login_is_full() {
    let e = env();
    pinned_on_credit_login(&e);
    let before = pin_file(&e);
    let t0 = now();
    D_CLOCK.store(t0, Ordering::SeqCst);
    let reset = t0 + 2 * HOUR;
    store(&e, "spare", reading(t0 - 600, 100.0, reset, 40.0));
    let state = pin::read(&e.rs);
    let spare = n("spare");
    let out = pin::unserving(&e.rs, &state, Some(&spare), &BTreeMap::new(), t0);
    assert!(matches!(
        pin::gate(&state, Some(&spare), &out),
        Gate::Ignored(_)
    ));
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
    let hold = pin::status_line(&state, Some(&spare), &out).unwrap();
    assert!(hold.starts_with("hold: spare (not followed"), "{hold}");
}

fn kind(b: Option<(&'static str, i64)>) -> Option<(String, i64)> {
    b.map(|(k, u)| (k.to_string(), u))
}
#[test]
fn the_reading_rule() {
    let now = 1_800_000_000;
    let at = now - 600;
    let s = |pct: f64, reset: i64| kind(full_window(&reading(at, pct, reset, 20.0), now));
    // A full session with its reset ahead counts, until that reset.
    assert_eq!(
        s(100.0, now + HOUR),
        Some((SESSION_LIMIT.into(), now + HOUR))
    );
    // Above 100 is clamped and counts too.
    assert_eq!(
        s(103.0, now + HOUR),
        Some((SESSION_LIMIT.into(), now + HOUR))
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
        Some((WEEK_LIMIT.into(), at + 4 * DAY))
    );
    // A usage-limit failure's session was set from a message: only its week counts.
    let mut failed = reading(at, 100.0, now + HOUR, 20.0);
    failed.source = ReadingSource::UsageLimitFailure;
    assert_eq!(kind(full_window(&failed, now)), None);
    failed.seven_day.as_mut().unwrap().used_percentage = 100.0;
    assert_eq!(
        kind(full_window(&failed, now)),
        Some((WEEK_LIMIT.into(), at + 4 * DAY))
    );
    // One model's week at 100% leaves the login free for the others.
    let mut model = reading(at, 10.0, now + HOUR, 20.0);
    model.week_models.push(ModelWeek {
        label: "opus".into(),
        used_percentage: 100.0,
        resets_at: Some(now + DAY),
        observed_at: at,
        login: None,
        all_models: None,
    });
    assert_eq!(kind(full_window(&model, now)), None);
}
