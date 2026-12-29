//! Issue #3488: a failed live re-read does not keep a live login that has a
//! limit event this cycle (issue #3997: a step's limit handed to the cycle).
//!
//! The real `run_cycle` runs on a temporary profile root with the #2211
//! stand-in usage source (`lane!`), the same set-up as the #3458 tests. The
//! live re-read always fails. The logins are invented (`work`, `spare`) and
//! the figures are synthetic. The tests assert on outcomes and on the
//! recorded advisory; they pin no wording, no time and no retry count.

use super::super::cycle::{Ctx, CycleOutcome, Mode, run_cycle};
use super::super::fresh_msg;
use super::super::spend_blocks::{SPEND_LIMIT, kind_label};
use super::super::step_block::handoff;
use super::super::tests_issue_1870::rd;
use super::super::tests_revalidate_cause::{ctx_with, log_of};
use super::super::tests_swap::{Env, env, ino_at};
use super::tests_issue_2211_cycle::Live;
use crate::commands::profile::auto_switch::kit::now;
use crate::commands::profile::name::ProfileName;
use std::sync::atomic::Ordering;
use std::time::Duration;

const INTERVAL: i64 = 120;

/// A reading as the stand-in lanes expect it; no reset time is supplied.
fn in_window(p: super::super::decide::Probed, _resets: i64) -> super::super::decide::Probed {
    p
}

fn work() -> ProfileName {
    ProfileName::parse("work").unwrap()
}

lane!(limited_swap);
lane!(no_event);
lane!(limited_alone);

/// The live re-read that always fails.
fn live_fails(
    _: &Ctx,
    _: &ProfileName,
    _: Duration,
) -> (
    super::super::decide::Probed,
    Option<super::super::measure::ProbeLabel>,
) {
    (super::super::decide::Probed::failed(), None)
}

fn cycle_with(
    clock: fn() -> i64,
    measure: super::super::cycle::MeasureFn,
    confirm: super::super::fresh::RereadFn,
) -> (Env, Ctx) {
    let e = env();
    let mut c = ctx_with(&e, measure);
    c.reread = Some(confirm);
    c.reread_live = Some(live_fails);
    c.now = clock;
    c.settings.interval = INTERVAL as u64;
    c.settings.session_at = 70;
    c.settings.margin = 5;
    (e, c)
}

/// Hands a spend limit a step met on `who` to the next cycle.
fn limit_event(e: &Env, who: &str) {
    let who = ProfileName::parse(who).unwrap();
    assert!(handoff::hand_on(&e.rs, &who, now() - 60, None, SPEND_LIMIT));
}

/// The cached live reading is old and under the swap point, so the cycle
/// reads it again; `work` is the live login.
fn live_script(lane_live: &std::sync::Mutex<Vec<Live>>, lane_clock: &std::sync::atomic::AtomicI64) {
    lane_clock.store(now(), Ordering::SeqCst);
    *lane_live.lock().unwrap() = vec![Live::Passive(40.0, 14.0, 3 * INTERVAL)];
}

#[test]
fn a_failed_live_reread_with_a_limit_event_swaps_to_a_usable_target() {
    live_script(&limited_swap::LIVE, &limited_swap::CLOCK);
    *limited_swap::OTHERS.lock().unwrap() = vec![("spare", rd(0.0, 0.0, None))];
    let (e, mut c) = cycle_with(
        limited_swap::clock,
        limited_swap::measure,
        limited_swap::confirm,
    );
    limit_event(&e, "work");
    let got = run_cycle(&mut c, Mode::Watch).unwrap();
    let log = log_of(&e);
    assert_eq!(
        got,
        CycleOutcome::Swapped,
        "no swap off a login with a limit event: {log}"
    );
    assert_ne!(
        ino_at(&e.live()),
        Some(e.l),
        "work is no longer live: {log}"
    );
    assert!(!log.contains(&fresh_msg::kept_live(&work())), "{log}");
    // Issue #4151: the swap names the limit event as its reason, and which.
    let swap = log.lines().find(|l| l.contains("swap work->spare "));
    let swap = swap.unwrap_or_else(|| panic!("no swap line: {log}"));
    assert!(swap.contains(" reason=limit-event"), "{swap}");
    assert!(swap.contains(kind_label(SPEND_LIMIT)), "{swap}");
}

#[test]
fn a_failed_live_reread_with_no_limit_event_keeps_the_live_login() {
    live_script(&no_event::LIVE, &no_event::CLOCK);
    *no_event::OTHERS.lock().unwrap() = vec![("spare", rd(0.0, 0.0, None))];
    let (e, mut c) = cycle_with(no_event::clock, no_event::measure, no_event::confirm);
    let got = run_cycle(&mut c, Mode::Watch).unwrap();
    let log = log_of(&e);
    assert_ne!(got, CycleOutcome::Swapped, "{log}");
    assert_eq!(ino_at(&e.live()), Some(e.l), "work's login stays live");
    assert!(
        log.contains(&fresh_msg::kept_live(&work())),
        "the keep-live line is missing: {log}"
    );
}

#[test]
fn a_failed_live_reread_with_a_limit_event_and_no_usable_target_alerts() {
    live_script(&limited_alone::LIVE, &limited_alone::CLOCK);
    *limited_alone::OTHERS.lock().unwrap() = vec![("spare", rd(100.0, 100.0, None))];
    let (e, mut c) = cycle_with(
        limited_alone::clock,
        limited_alone::measure,
        limited_alone::confirm,
    );
    limit_event(&e, "work");
    let got = run_cycle(&mut c, Mode::Watch).unwrap();
    let log = log_of(&e);
    assert_eq!(
        got,
        CycleOutcome::Alerted,
        "a stay on a login with a limit event: {log}"
    );
    assert_eq!(ino_at(&e.live()), Some(e.l), "nothing to swap to: {log}");
    assert!(!log.contains(&fresh_msg::kept_live(&work())), "{log}");
}
