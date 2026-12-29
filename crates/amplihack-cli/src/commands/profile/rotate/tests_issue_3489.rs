//! Issue #3489: a failed live re-read weighs the high-use evidence of #3413
//! on the live login's held readings.
//!
//! The real `run_cycle` runs on a temporary profile root with the #2211
//! stand-in usage source (`lane!`), the same set-up as the #3458 and #3488
//! tests. The stand-in readings give no reset times, so the ledger records no
//! peaks and the evidence can only come from the held readings. The live
//! re-read always fails. The logins are invented (`work`, `spare`) and the
//! figures are synthetic. The expected evidence is computed by the rotator's
//! own function from the same readings; the tests pin no wording, no time, no
//! interval and no retry count.
//!
//! Issue #4151: after a failed re-read the projection looks as far ahead as
//! after a good reading. That case replays the figures of the report.

use super::super::cycle::{Ctx, CycleOutcome, Mode, run_cycle};
use super::super::damp::high_use::{Evidence, known_high_by};
use super::super::decide::Probed;
use super::super::fresh_msg;
use super::super::ledger::high_water::HighWater;
use super::super::tests_issue_1870::rd;
use super::super::tests_revalidate_cause::{ctx_with, log_of};
use super::super::tests_swap::{Env, env, ino_at};
use super::tests_issue_2211_cycle::Live;
use crate::commands::profile::auto_switch::kit::now;
use crate::commands::profile::name::ProfileName;
use std::sync::Mutex;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;

const INTERVAL: i64 = 120;

/// A reading as the stand-in lanes expect it; no reset time is supplied.
fn in_window(p: Probed, _resets: i64) -> Probed {
    p
}

fn work() -> ProfileName {
    ProfileName::parse("work").unwrap()
}

lane!(rising);
lane!(flat);
lane!(replay);
lane!(boundary);

/// The live re-read that always fails.
fn live_fails(
    _: &Ctx,
    _: &ProfileName,
    _: Duration,
) -> (Probed, Option<super::super::measure::ProbeLabel>) {
    (Probed::failed(), None)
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

/// `spare` with room: headroom 60. `work` with a healthy reading at 50% or
/// less gains at most 10 from a move, below the default `--upgrade-margin`,
/// so those cycles stay; at the 70% threshold `spare` has 30 more headroom,
/// above `--margin`.
fn spare() -> Vec<(&'static str, Probed)> {
    vec![("spare", rd(0.0, 40.0, None))]
}

/// One watch cycle at `at` on a lane, with the live login reading `live`.
fn cycle_at(
    c: &mut Ctx,
    (clock, script): (&AtomicI64, &Mutex<Vec<Live>>),
    at: i64,
    live: Live,
) -> CycleOutcome {
    clock.store(at, Ordering::SeqCst);
    *script.lock().unwrap() = vec![live];
    run_cycle(c, Mode::Watch).unwrap()
}

/// What the rotator's own evidence function finds for `work` on the
/// readings the cycles so far have held, at `t`, with no swap recorded. The
/// cycle at `t` follows a late one, so it looks two intervals ahead.
fn evidence_at(c: &Ctx, t: i64) -> Option<Evidence> {
    let none = HighWater::default();
    let until = t + 2 * INTERVAL;
    known_high_by(
        &c.live_series,
        &none,
        &work(),
        i64::MIN,
        until,
        t,
        &c.settings,
    )
}

#[test]
fn a_failed_live_reread_with_held_readings_projected_past_the_threshold_swaps() {
    let lane = (&rising::CLOCK, &rising::LIVE);
    *rising::OTHERS.lock().unwrap() = spare();
    let (e, mut c) = cycle_with(rising::clock, rising::measure, rising::confirm);
    let t0 = now();
    // Two direct readings one interval apart, rising and below the threshold.
    for (i, session) in [40.0, 50.0].into_iter().enumerate() {
        let at = t0 + INTERVAL * i64::try_from(i).unwrap();
        let got = cycle_at(&mut c, lane, at, Live::Direct(session, 14.0));
        assert_ne!(got, CycleOutcome::Swapped, "cycle {i}: {}", log_of(&e));
    }
    // Three intervals later the cached reading is still the last one, and
    // the rise would have crossed `--session-at` before now.
    let t = t0 + 4 * INTERVAL;
    let want = evidence_at(&c, t);
    assert!(
        matches!(want, Some(Evidence::Projection { .. })),
        "the held readings project past the threshold: {want:?}"
    );
    let got = cycle_at(&mut c, lane, t, Live::Passive(50.0, 14.0, 3 * INTERVAL));
    let log = log_of(&e);
    assert_eq!(got, CycleOutcome::Swapped, "{log}");
    assert_ne!(
        ino_at(&e.live()),
        Some(e.l),
        "work is no longer live: {log}"
    );
    let evidence = format!("; {}", want.unwrap());
    assert!(
        log.contains(&evidence),
        "the swap line ends with the evidence: {log}"
    );
    assert!(!log.contains(&fresh_msg::kept_live(&work())), "{log}");
}

#[test]
fn a_failed_live_reread_with_held_readings_well_below_the_threshold_keeps_the_live_login() {
    let lane = (&flat::CLOCK, &flat::LIVE);
    *flat::OTHERS.lock().unwrap() = spare();
    let (e, mut c) = cycle_with(flat::clock, flat::measure, flat::confirm);
    let t0 = now();
    for i in 0..2 {
        let got = cycle_at(&mut c, lane, t0 + INTERVAL * i, Live::Direct(20.0, 14.0));
        assert_ne!(got, CycleOutcome::Swapped, "cycle {i}: {}", log_of(&e));
    }
    let t = t0 + 4 * INTERVAL;
    assert_eq!(
        evidence_at(&c, t),
        None,
        "flat readings far below the threshold"
    );
    let got = cycle_at(&mut c, lane, t, Live::Passive(20.0, 14.0, 3 * INTERVAL));
    let log = log_of(&e);
    assert_ne!(got, CycleOutcome::Swapped, "{log}");
    assert_eq!(
        ino_at(&e.live()),
        Some(e.l),
        "work's login stays live: {log}"
    );
    assert!(
        log.contains(&fresh_msg::kept_live(&work())),
        "the keep-live line is missing: {log}"
    );
}

/// Issue #4151: session 66, 72 and 75 within two minutes, then 66 from the
/// cached reading and 66 from the re-read, twice. At the second of those
/// cycles the rise crosses `--session-at` before the next cycle can read
/// again, though not before the cycle's own clock. `spare` is at 70%, below
/// the 75% `work` last read and above the 66% the cycle rejected.
#[test]
fn a_failed_reread_of_a_fast_rising_login_swaps_within_the_look_ahead() {
    let lane = (&replay::CLOCK, &replay::LIVE);
    *replay::OTHERS.lock().unwrap() = vec![("spare", rd(70.0, 52.0, None))];
    let mut older = rd(66.0, 84.0, None);
    older.text = true;
    *replay::REREAD.lock().unwrap() = vec![older];
    let (e, mut c) = cycle_with(replay::clock, replay::measure, replay::confirm);
    c.reread_live = Some(replay::reread);
    c.settings.interval = 60;
    c.settings.session_at = 90;
    c.settings.upgrade_margin = 100;
    let t0 = now();
    for (after, session, week) in [(0, 66.0, 84.0), (54, 72.0, 85.0), (109, 75.0, 85.0)] {
        let got = cycle_at(&mut c, lane, t0 + after, Live::Direct(session, week));
        assert_ne!(got, CycleOutcome::Swapped, "{}", log_of(&e));
    }
    let stale = Live::Passive(66.0, 84.0, 0);
    cycle_at(&mut c, lane, t0 + 171, stale.clone());
    let got = cycle_at(&mut c, lane, t0 + 231, stale);
    let log = log_of(&e);
    assert_eq!(got, CycleOutcome::Swapped, "{log}");
    assert_ne!(
        ino_at(&e.live()),
        Some(e.l),
        "work is no longer live: {log}"
    );
}

/// Issue #4151: two readings one interval apart that project to exactly
/// `--session-at` at the look-ahead, which a good reading counts as reached.
/// The fractional pair reaches it only up to rounding.
#[test]
fn a_failed_reread_projecting_exactly_to_the_threshold_swaps() {
    let lane = (&boundary::CLOCK, &boundary::LIVE);
    *boundary::OTHERS.lock().unwrap() = vec![("spare", rd(9.0, 52.0, None))];
    for (first, second) in [(60.0, 70.0), (50.1, 63.4)] {
        let (e, mut c) = cycle_with(boundary::clock, boundary::measure, boundary::confirm);
        c.settings.interval = 60;
        c.settings.session_at = 90;
        c.settings.upgrade_margin = 100;
        let t0 = now();
        for (after, session) in [(0, first), (60, second)] {
            let got = cycle_at(&mut c, lane, t0 + after, Live::Direct(session, 14.0));
            assert_ne!(got, CycleOutcome::Swapped, "{}", log_of(&e));
        }
        let got = cycle_at(&mut c, lane, t0 + 120, Live::Passive(first, 14.0, 0));
        assert_eq!(got, CycleOutcome::Swapped, "{first}: {}", log_of(&e));
    }
}
