//! Issue #3804: a live re-read that returns the stale reading's own figures
//! and observation time is not fresh.
//!
//! The real `run_cycle` runs on a temporary profile root with the #2211
//! stand-in usage source (`lane!`), as in the #3489 tests. The live login
//! read 62% and then 72% six minutes apart; the cached reading then stays at
//! the 72% reading, and each live re-read returns a scripted reading. The
//! logins are invented (`work`, `spare`) and the figures are synthetic. The
//! tests pin no wording, timer or retry count: lines are built by the
//! rotator's own `fresh_msg` functions.

use super::super::cycle::{Ctx, CycleOutcome, Mode, run_cycle};
use super::super::decide::Probed;
use super::super::fresh_msg::{self, Source};
use super::super::tests_issue_1870::rd;
use super::super::tests_revalidate_cause::{ctx_with, log_of};
use super::super::tests_swap::{Env, env};
use super::tests_issue_2211_cycle::Live;
use crate::commands::profile::auto_switch::kit::now;
use crate::commands::profile::name::ProfileName;
use std::sync::atomic::Ordering;

const INTERVAL: i64 = 300;
const WEEK: f64 = 15.0;
/// The seconds between the two good points: 62% then 72%.
const GAP: i64 = 360;
const CYCLE: i64 = 60;
const CYCLES: i64 = 20;

/// A reading as the stand-in lanes expect it; no reset time is supplied.
fn in_window(p: Probed, _resets: i64) -> Probed {
    p
}

fn work() -> ProfileName {
    ProfileName::parse("work").unwrap()
}

lane!(repeated);
lane!(idle);
lane!(single);

fn setup(
    clock: fn() -> i64,
    measure: super::super::cycle::MeasureFn,
    live: super::super::fresh::RereadFn,
    confirm: super::super::fresh::RereadFn,
) -> (Env, Ctx) {
    let e = env();
    let mut c = ctx_with(&e, measure);
    c.reread = Some(confirm);
    c.reread_live = Some(live);
    c.now = clock;
    c.settings.interval = INTERVAL as u64;
    c.settings.session_at = 95;
    c.settings.margin = 3;
    (e, c)
}

/// The cycle `k` (from 1) after the 72% point at `t1`, at which the session
/// use projected from 62% and 72% first reaches `--session-at`.
fn first_reaching() -> i64 {
    (1..=CYCLES)
        .find(|k| 72.0 + 10.0 / GAP as f64 * (k * CYCLE) as f64 >= 95.0)
        .unwrap()
}

/// Runs the good points `goods` (`GAP` apart, ending at the returned `t1`),
/// then up to [`CYCLES`] cycles a minute apart with the cached reading
/// still at 72% from `t1`. Returns `t1` and the cycle that swapped, if any;
/// `check` sees the log after each later cycle.
macro_rules! run {
    ($lane:ident, $goods:expr, $reread:expr, $check:expr) => {{
        *$lane::OTHERS.lock().unwrap() = vec![("spare", rd(0.0, 65.0, None))];
        let (e, mut c) = setup($lane::clock, $lane::measure, $lane::reread, $lane::confirm);
        let goods: &[f64] = $goods;
        let t0 = now();
        let t1 = t0 + GAP * (goods.len() as i64 - 1);
        *$lane::REREAD.lock().unwrap() = vec![$reread(t1)];
        let mut cycle = |at: i64, live: Live| {
            $lane::CLOCK.store(at, Ordering::SeqCst);
            *$lane::LIVE.lock().unwrap() = vec![live];
            run_cycle(&mut c, Mode::Watch).unwrap()
        };
        for (i, s) in goods.iter().enumerate() {
            let got = cycle(t0 + GAP * i as i64, Live::Direct(*s, WEEK));
            assert_ne!(got, CycleOutcome::Swapped, "good point {i}: {}", log_of(&e));
        }
        let mut swapped = None;
        for k in 1..=CYCLES {
            let got = cycle(t1 + k * CYCLE, Live::Passive(72.0, WEEK, k * CYCLE));
            $check(k, &log_of(&e));
            if got == CycleOutcome::Swapped {
                swapped = Some(k);
                break;
            }
        }
        (e, t1, swapped)
    }};
}

/// Each `STALE_LIVE` line in `log` is followed by the line `source`.
fn each_stale_names(log: &str, source: &str) {
    let lines: Vec<&str> = log.lines().collect();
    let stale: Vec<usize> = (lines.iter().enumerate())
        .filter(|(_, l)| l.contains(fresh_msg::STALE_LIVE))
        .map(|(i, _)| i)
        .collect();
    assert!(!stale.is_empty(), "no re-read was made: {log}");
    for i in stale {
        let next = lines.get(i + 1).copied().unwrap_or_default();
        assert!(next.contains(source), "line {i} names no source: {log}");
    }
}

#[test]
fn a_reread_repeating_the_stale_reading_fails_and_the_projection_swaps() {
    let failed = fresh_msg::failed(&work());
    let (e, t1, swapped) = run!(
        repeated,
        &[62.0, 72.0],
        |t1| rd(72.0, WEEK, Some(t1)),
        |k: i64, log: &str| {
            // Within the interval the repeat is a failed re-read.
            if k * CYCLE < INTERVAL && log.contains(fresh_msg::STALE_LIVE) {
                assert!(log.contains(&failed), "cycle {k}: {log}");
            }
        }
    );
    let log = log_of(&e);
    let source = fresh_msg::answered(&work(), Source::Direct, &rd(72.0, WEEK, Some(t1)));
    each_stale_names(&log, &source);
    let first = first_reaching();
    let k = swapped.unwrap_or_else(|| panic!("no swap: {log}"));
    assert!(k <= first, "swap at cycle {k}, after cycle {first}: {log}");
    let projected = 72.0 + 10.0 / GAP as f64 * (k * CYCLE) as f64;
    assert!(projected >= 95.0, "swap at cycle {k} before 95%: {log}");
}

#[test]
fn rereads_with_new_observation_times_are_fresh_and_the_login_is_kept() {
    let (e, _, swapped) = run!(
        idle,
        &[62.0, 72.0],
        |_| rd(72.0, WEEK, None),
        |_, _: &str| {}
    );
    let log = log_of(&e);
    assert_eq!(swapped, None, "{log}");
    assert!(!log.contains(&fresh_msg::failed(&work())), "{log}");
    let source = fresh_msg::answered(&work(), Source::Direct, &rd(72.0, WEEK, None));
    each_stale_names(&log, &source);
}

#[test]
fn one_good_point_gives_no_projection_and_the_login_is_kept() {
    let (e, _, swapped) = run!(
        single,
        &[72.0],
        |t1| rd(72.0, WEEK, Some(t1)),
        |_, _: &str| {}
    );
    assert_eq!(swapped, None, "{}", log_of(&e));
}

/// The still-stale rule: the last point reaches `--session-at` by the
/// cycle's clock only with a rising rate.
#[test]
fn reaches_by_needs_a_rising_rate_that_crosses_by_the_clock() {
    use super::super::fresh::live::{Point, reaches_by};
    use super::super::settings;
    let mut s = settings::resolve(&super::super::TuneFlags::default(), None, &|_| None).unwrap();
    s.session_at = 95;
    let last = Point {
        at: 1_000,
        session: 72.0,
        resets: None,
    };
    let rate = Some(10.0 / GAP as f64);
    assert!(!reaches_by(&last, rate, 1_000 + 780, &s), "short of 95%");
    assert!(reaches_by(&last, rate, 1_000 + 840, &s), "past 95%");
    for flat in [None, Some(0.0), Some(-0.1)] {
        assert!(!reaches_by(&last, flat, 1_000 + 100_000, &s), "{flat:?}");
    }
}
