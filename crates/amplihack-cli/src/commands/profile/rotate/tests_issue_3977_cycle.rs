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

/// Part 2. The live week rises 2 points a cycle, as F did from 94 to 96 and
/// from 97 to 99, until it reaches 100 per cent. B to E sat at s=0 w=98.
const RISING: [(f64, f64); 4] = [(10.0, 94.0), (12.0, 96.0), (14.0, 98.0), (15.0, 100.0)];

/// Runs `live` with `others` as the targets, at the default `--week-at`,
/// so a target at 98 per cent is above the week ceiling as in the issue.
/// Gives the cycle that swapped, if any, and the rotate log. Each test runs
/// on a lane of its own: the lanes are statics.
macro_rules! replay {
    ($l:ident, $live:expr, $others:expr) => {{
        use $l as l;
        *l::OTHERS.lock().unwrap() = $others;
        l::STEP.store(0, Ordering::SeqCst);
        let e = env();
        let mut c = setup(&e, l::clock, l::measure, l::confirm);
        c.settings.week_at = 100;
        let t0 = now();
        let mut moved = None;
        for (i, (s, w)) in $live.iter().enumerate() {
            l::CLOCK.store(t0 + CYCLE * i as i64, Ordering::SeqCst);
            *l::LIVE.lock().unwrap() = vec![Live::Direct(*s, *w)];
            if run_cycle(&mut c, Mode::Watch).unwrap() == CycleOutcome::Swapped {
                moved = Some(i);
                break;
            }
        }
        (moved, log_of(&e))
    }};
}

lane!(pass_over);

/// Part 2. At the cycle the live week reaches 100 per cent, a target at 98
/// per cent would reach 100 within the look-ahead at the live login's
/// measured week rate (2 points in 55 seconds), so it is passed over. On
/// main it was taken as weekly room above the ceiling, as B to E were.
#[test]
fn a_target_at_98_per_cent_that_cannot_last_is_passed_over() {
    let (moved, log) = replay!(pass_over, RISING, vec![("spare", rd(0.0, 98.0, None))]);
    assert_eq!(moved, None, "{log}");
    assert!(swap_lines(&log).is_empty(), "{log}");
    assert!(log.contains("work:s=15%,w=100%"), "{log}");
}

/// Part 2. The issue's average rise: 1.5 points a cycle, the week of F
/// from 93 to 99 over four cycles. A target at 98 per cent projects to
/// 99.5 at the next reading: past 99, the reading the issue's 429 followed,
/// so it is passed over. With the limit at 100 it was taken, and ran out at
/// the cycle after the move.
const AVERAGE: [(f64, f64); 4] = [(10.0, 95.5), (12.0, 97.0), (14.0, 98.5), (15.0, 100.0)];

lane!(pass_over_average);

#[test]
fn a_target_at_98_per_cent_is_passed_over_at_the_average_rise() {
    let (moved, log) = replay!(
        pass_over_average,
        AVERAGE,
        vec![("spare", rd(0.0, 98.0, None))]
    );
    assert_eq!(moved, None, "{log}");
    assert!(swap_lines(&log).is_empty(), "{log}");
}

lane!(lasts);

/// Part 2. A target above the ceiling that lasts at the same rate (96 per
/// cent plus 2 points stays below 99) is still taken at that cycle.
#[test]
fn a_target_above_the_ceiling_that_lasts_is_taken() {
    let (moved, log) = replay!(lasts, RISING, vec![("spare", rd(0.0, 96.0, None))]);
    assert_eq!(moved, Some(RISING.len() - 1), "{log}");
    let swaps = swap_lines(&log);
    assert_eq!(swaps.len(), 1, "{log}");
    assert!(swaps[0].contains("work->spare"), "{log}");
}

lane!(fallback);

/// Part 3. The 09:44:52Z state: the live login at s=43 w=99 and rising, the
/// one plan target at s=0 w=98, and `reserve`, a plan login with its week
/// spent, named as the credit fallback. At the default `--week-at` the
/// cycle that reads 99 per cent projects the live week to 101 per cent: the
/// live login cannot last to the next move, and the target cannot either
/// (part 2). A forecast alone spends no credits (issue #4237), so the host
/// stays while either has room, and takes the fallback once both are full.
#[test]
fn the_credit_fallback_is_taken_only_once_no_plan_login_has_room() {
    use super::super::settings::CreditFallback;
    use super::super::tests_swap::{CREDS, login, private};
    use fallback as l;
    *l::OTHERS.lock().unwrap() = vec![
        ("spare", rd(0.0, 98.0, None)),
        ("reserve", rd(0.0, 100.0, None)),
    ];
    let e = env();
    e.store
        .add(&super::super::tests_swap::n("reserve"))
        .unwrap();
    let account = serde_json::json!({"oauthAccount": {
        "accountUuid": "u-reserve", "emailAddress": "reserve@example.com"}});
    private(&e.root.join("reserve/.claude.json"), &account.to_string());
    login(&e.root.join("reserve").join(CREDS));
    let mut c = setup(&e, l::clock, l::measure, l::confirm);
    c.settings.week_at = 100;
    c.settings.credit_fallback = CreditFallback::of("reserve");
    let t0 = now();
    let mut moved = None;
    for (i, (s, w)) in F.iter().enumerate() {
        l::CLOCK.store(t0 + CYCLE * i as i64, Ordering::SeqCst);
        *l::LIVE.lock().unwrap() = vec![Live::Direct(*s, *w)];
        if run_cycle(&mut c, Mode::Watch).unwrap() == CycleOutcome::Swapped {
            moved = Some(i);
            break;
        }
    }
    assert_eq!(moved, None, "{}", log_of(&e));
    *l::OTHERS.lock().unwrap() = vec![
        ("spare", rd(0.0, 100.0, None)),
        ("reserve", rd(0.0, 100.0, None)),
    ];
    l::CLOCK.store(t0 + CYCLE * F.len() as i64, Ordering::SeqCst);
    *l::LIVE.lock().unwrap() = vec![Live::Direct(45.0, 100.0)];
    let out = run_cycle(&mut c, Mode::Watch).unwrap();
    let log = log_of(&e);
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    let swaps = swap_lines(&log);
    assert_eq!(swaps.len(), 1, "{log}");
    assert!(swaps[0].contains("work->reserve"), "{log}");
    assert!(log.contains("moving onto credit fallback reserve"), "{log}");
}

lane!(shared_target);

/// Part 2, the 11:10:23Z case. Two hosts use the same logins. This host's
/// live login has its week spent; it moves to `spare`, read at 62 per cent
/// of its session, which the other host has just begun to use. Drawn on by
/// both, `spare` reads 87 per cent one cycle later and 100 per cent the
/// cycle after. The rate the live login showed before the move says
/// nothing of the other host's draw. The series of `spare` starts at the
/// reading the move was confirmed on, so the cycle that reads 87 per cent
/// has its own rise of 25 points, projects past `--session-at` (95) and moves
/// on to `other`, whose session has just reset. On main the series started
/// empty at each move: one point and no rate, so it stayed until 100.
#[test]
fn a_target_that_rises_after_the_move_is_left_before_it_runs_out() {
    use super::super::tests_swap::{CREDS, login, n, private};
    use shared_target as l;
    let e = env();
    e.store.add(&n("other")).unwrap();
    let account = serde_json::json!({"oauthAccount": {
        "accountUuid": "u-other", "emailAddress": "other@example.com"}});
    private(&e.root.join("other/.claude.json"), &account.to_string());
    login(&e.root.join("other").join(CREDS));
    let mut c = setup(&e, l::clock, l::measure, l::confirm);
    c.settings.session_at = 95; // 87 per cent is below it: only a projection moves.
    // Before the move `other` has no session room; it resets after it.
    let cycles: [(Live, Vec<(&'static str, Probed)>); 3] = [
        (
            Live::Direct(20.0, 98.0),
            vec![
                ("spare", rd(62.0, 30.0, None)),
                ("other", rd(100.0, 10.0, None)),
            ],
        ),
        (
            Live::Direct(87.0, 31.0),
            vec![
                ("work", rd(0.0, 98.0, None)),
                ("other", rd(0.0, 10.0, None)),
            ],
        ),
        (
            Live::Direct(100.0, 32.0),
            vec![
                ("work", rd(0.0, 98.0, None)),
                ("other", rd(0.0, 10.0, None)),
            ],
        ),
    ];
    let t0 = now();
    let mut moves = Vec::new();
    for (i, (live, others)) in cycles.into_iter().enumerate() {
        l::CLOCK.store(t0 + CYCLE * i as i64, Ordering::SeqCst);
        l::STEP.store(0, Ordering::SeqCst);
        *l::LIVE.lock().unwrap() = vec![live];
        *l::OTHERS.lock().unwrap() = others;
        if run_cycle(&mut c, Mode::Watch).unwrap() == CycleOutcome::Swapped {
            moves.push(i);
            if moves.len() == 2 {
                break;
            }
        }
    }
    let log = log_of(&e);
    let swaps = swap_lines(&log);
    assert_eq!(moves, vec![0, 1], "{log}");
    assert!(swaps[0].contains("work->spare"), "{log}");
    assert!(swaps[1].contains("spare->other"), "{log}");
    assert!(swaps[1].contains("reason=projected"), "{log}");
}
