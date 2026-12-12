//! Issue #3804: after failed live re-reads, readings that repeat one figure
//! while the series rose before the gap are not fresh.
//!
//! The real `run_cycle` runs on a temporary profile root with a private HOME
//! and a stand-in ledger (`tests_swap::env`), and the #2211 stand-in readers
//! (`lane!`). The live login reads two good direct points six minutes apart;
//! its cached reading then stays at the second point, and each live re-read
//! answers from a script: five failures, then a direct reading stamped with
//! the cycle's clock, as the usage source stamps a new observation time. The
//! logins are invented (`work`, `spare`) and the figures synthetic. The tests
//! pin no wording, timer or retry count.

use super::super::cycle::{Ctx, CycleOutcome, Mode, run_cycle};
use super::super::decide::{Probed, Reading};
use super::super::fresh_msg::{self, Source};
use super::super::measure::ProbeLabel;
use super::super::tests_issue_1870::rd;
use super::super::tests_revalidate_cause::{ctx_with, log_of};
use super::super::tests_swap::{Env, env};
use super::tests_issue_2211_cycle::Live;
use crate::commands::profile::auto_switch::kit::now;
use crate::commands::profile::name::ProfileName;
use std::sync::atomic::Ordering;
use std::time::Duration;

const INTERVAL: i64 = 300;
const SESSION_AT: u8 = 95;
const WEEK: f64 = 15.0;
/// The seconds between the two good points.
const GAP: i64 = 360;
const CYCLE: i64 = 60;
const CYCLES: i64 = 30;
/// The failed live re-reads before the first answered one.
const FAILED: usize = 5;

/// A reading as the stand-in lanes expect it; no reset time is supplied.
fn in_window(p: Probed, _resets: i64) -> Probed {
    p
}

fn work() -> ProfileName {
    ProfileName::parse("work").unwrap()
}

lane!(incident);
lane!(flat);
lane!(changed);
lane!(changed_high);

fn setup(
    e: &Env,
    clock: fn() -> i64,
    measure: super::super::cycle::MeasureFn,
    live: super::super::fresh::RereadFn,
    confirm: super::super::fresh::RereadFn,
) -> Ctx {
    let mut c = ctx_with(e, measure);
    c.reread = Some(confirm);
    c.reread_live = Some(live);
    c.now = clock;
    c.settings.interval = INTERVAL as u64;
    c.settings.session_at = SESSION_AT;
    c.settings.margin = 3;
    c
}

/// The live re-read of `$lane`: its scripted answer, stamped with the
/// lane's clock when it read figures.
macro_rules! stamped {
    ($lane:ident) => {{
        fn read(c: &Ctx, who: &ProfileName, left: Duration) -> (Probed, Option<ProbeLabel>) {
            let (mut p, label) = $lane::reread(c, who, left);
            if p.reading != Reading::Failed {
                p.observed_at = Some($lane::clock());
            }
            (p, label)
        }
        read
    }};
}

/// Runs the good direct points `goods` (`GAP` apart, the last at the
/// returned `t1`), then up to [`CYCLES`] cycles a minute apart with the
/// cached reading still at the last good figure from `t1`. The live
/// re-reads answer [`FAILED`] failures, then `answer` stamped with the
/// clock. Returns the environment, `t1` and the cycle that swapped, if any.
macro_rules! run {
    ($lane:ident, $goods:expr, $answer:expr) => {{
        *$lane::OTHERS.lock().unwrap() = vec![("spare", rd(0.0, 65.0, None))];
        let mut answers = vec![Probed::failed(); FAILED];
        answers.push($answer);
        *$lane::REREAD.lock().unwrap() = answers;
        let e = env();
        let mut c = setup(
            &e,
            $lane::clock,
            $lane::measure,
            stamped!($lane),
            $lane::confirm,
        );
        let goods: &[f64] = $goods;
        let last = *goods.last().unwrap();
        let t0 = now();
        let t1 = t0 + GAP * (goods.len() as i64 - 1);
        let mut cycle = |at: i64, live: Live| {
            $lane::CLOCK.store(at, Ordering::SeqCst);
            *$lane::LIVE.lock().unwrap() = vec![live];
            run_cycle(&mut c, Mode::Watch).unwrap()
        };
        for (i, s) in goods.iter().enumerate() {
            let got = cycle(t0 + GAP * i as i64, Live::Direct(*s, WEEK));
            assert_ne!(got, CycleOutcome::Swapped, "good point {i}: {}", log_of(&e));
        }
        let swapped = (1..=CYCLES).find(|k| {
            let got = cycle(t1 + k * CYCLE, Live::Passive(last, WEEK, k * CYCLE));
            got == CycleOutcome::Swapped
        });
        (e, t1, swapped)
    }};
}

/// The cycle after `t1` at which the session use projected from 62% and
/// 72% (`GAP` apart) first reaches `--session-at`.
fn first_reaching() -> i64 {
    let rate = 10.0 / GAP as f64;
    (1..=CYCLES)
        .find(|k| 72.0 + rate * (k * CYCLE) as f64 >= f64::from(SESSION_AT))
        .unwrap()
}

/// The incident: 62% then 72%, five failed re-reads, then direct re-reads
/// that answer 72% with new observation times. Without the rule each
/// answer is a fresh point, the rise leaves the series and no cycle swaps.
#[test]
fn repeats_after_failed_rereads_swap_when_the_projection_reaches_the_line() {
    let (e, t1, swapped) = run!(incident, &[62.0, 72.0], rd(72.0, WEEK, None));
    let log = log_of(&e);
    assert!(
        incident::live_calls() > FAILED,
        "no re-read answered: {log}"
    );
    let first = first_reaching();
    assert_eq!(swapped, Some(first), "{log}");
    // The re-read lines name the source and what it returned.
    let swap_at = t1 + first * CYCLE;
    for p in [Probed::failed(), rd(72.0, WEEK, Some(swap_at))] {
        let line = fresh_msg::answered(&work(), Source::Direct, &p);
        assert!(log.contains(&line), "{line}: {log}");
    }
}

/// The same repeats when the series did not rise before the gap: decided
/// as today, so the login is kept.
#[test]
fn repeats_after_failed_rereads_with_no_rise_before_the_gap_make_no_swap() {
    let (e, _, swapped) = run!(flat, &[72.0, 72.0], rd(72.0, WEEK, None));
    let log = log_of(&e);
    assert!(flat::live_calls() > FAILED, "no re-read answered: {log}");
    assert_eq!(swapped, None, "{log}");
}

/// A changed figure after the gap is decided on, as today: one below the
/// line keeps the login and ends the rule, so its own repeats are fresh;
/// one at the line swaps on the cycle that read it.
#[test]
fn a_changed_figure_after_failed_rereads_is_decided_on() {
    let (e, _, swapped) = run!(changed, &[62.0, 72.0], rd(80.0, WEEK, None));
    let log = log_of(&e);
    assert!(changed::live_calls() > FAILED + 1, "{log}");
    assert_eq!(swapped, None, "{log}");

    let (e, _, swapped) = run!(changed_high, &[62.0, 72.0], rd(96.0, WEEK, None));
    let log = log_of(&e);
    assert!(swapped.is_some(), "{log}");
    assert_eq!(changed_high::live_calls(), FAILED + 1, "{log}");
}
