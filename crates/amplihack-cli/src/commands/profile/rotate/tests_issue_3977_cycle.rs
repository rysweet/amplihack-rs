//! Issue #3977: replays of the issue's cycle sequence in real cycles.
//!
//! The real `run_cycle` runs on a temporary profile root with a private HOME
//! and a stand-in ledger (`tests_swap::env`), and the #2211 stand-in readers
//! (`lane!`). The logins are invented (`work` is the live login, `spare` a
//! target) and the figures are the issue's. Time is synthetic: each cycle
//! sets the lane's clock; there is no sleep and no wall-clock window.
//!
//! The issue's live login read, one cycle about every 55 seconds:
//! s 6, 13, 21, 31, 43 per cent and w 93, 94, 96, 97, 99 per cent. It
//! answered HTTP 429 after the last of these. The tests run with
//! `--interval 55` and `--week-at 98`, as the #3970 QA did.

use super::super::cycle::{Ctx, CycleOutcome, Mode, run_cycle};
use super::super::decide::Probed;
use super::super::tests_issue_1870::rd;
use super::super::tests_revalidate_cause::{ctx_with, log_of};
use super::super::tests_swap::{Env, env};
use super::tests_issue_2211_cycle::Live;
use crate::commands::profile::auto_switch::kit::now;
use std::sync::atomic::Ordering;

/// `--interval`, and the seconds between the issue's cycles.
pub(super) const CYCLE: i64 = 55;
pub(super) const WEEK_AT: u8 = 98;
/// The live login's readings, in order: (session, week).
pub(super) const F: [(f64, f64); 5] = [
    (6.0, 93.0),
    (13.0, 94.0),
    (21.0, 96.0),
    (31.0, 97.0),
    (43.0, 99.0),
];

/// A reading as the stand-in lanes expect it; no reset time is supplied.
fn in_window(p: Probed, _resets: i64) -> Probed {
    p
}

pub(super) fn setup(
    e: &Env,
    clock: fn() -> i64,
    measure: super::super::cycle::MeasureFn,
    confirm: super::super::fresh::RereadFn,
) -> Ctx {
    let mut c = ctx_with(e, measure);
    c.reread = Some(confirm);
    c.now = clock;
    c.settings.interval = CYCLE as u64;
    c.settings.week_at = WEEK_AT;
    c
}

/// Swap lines of the rotate log.
fn swap_lines(log: &str) -> Vec<&str> {
    log.lines()
        .filter(|l| {
            l.split_once(' ')
                .is_some_and(|(_, rest)| rest.starts_with("swap "))
        })
        .collect()
}

lane!(move_early);

/// Part 1. The week rises 1 to 2 points a cycle. The cycle that reads 97
/// per cent projects the week past `--week-at` within the look-ahead and
/// moves then, on `reason=projected`: before the reading of 99 per cent
/// that the 429 followed. On main the week had no projection, so the
/// rotator stayed until the week itself reached the threshold.
#[test]
fn the_week_projection_moves_before_the_reading_the_429_followed() {
    *move_early::OTHERS.lock().unwrap() = vec![("spare", spare())];
    let e = env();
    let mut c = setup(
        &e,
        move_early::clock,
        move_early::measure,
        move_early::confirm,
    );
    let t0 = now();
    let mut moved = None;
    for (i, (s, w)) in F.iter().enumerate() {
        move_early::CLOCK.store(t0 + CYCLE * i as i64, Ordering::SeqCst);
        *move_early::LIVE.lock().unwrap() = vec![Live::Direct(*s, *w)];
        if run_cycle(&mut c, Mode::Watch).unwrap() == CycleOutcome::Swapped {
            moved = Some(i);
            break;
        }
    }
    let log = log_of(&e);
    let last = F.len() - 1;
    assert!(
        moved.is_some_and(|i| i < last),
        "moved before the cycle that read 99%: {moved:?}\n{log}"
    );
    let swaps = swap_lines(&log);
    assert_eq!(swaps.len(), 1, "{log}");
    assert!(swaps[0].contains("work->spare"), "{log}");
    assert!(swaps[0].contains("reason=projected"), "{log}");
}

/// `spare` with room: week 80 per cent, so its headroom over the live login
/// stays below the default `--upgrade-margin` and no upgrade stands in for
/// the move under test.
pub(super) fn spare() -> Probed {
    rd(0.0, 80.0, None)
}
