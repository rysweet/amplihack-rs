//! Issue #3804: after failed live re-reads, readings that repeat one figure
//! while the series rises are not fresh.
//!
//! The real `run_cycle` runs on a temporary profile root with a private HOME
//! and a stand-in ledger (`tests_swap::env`), and the #2211 stand-in readers
//! (`lane!`). Each live re-read answers from a script, a direct reading
//! stamped with the cycle's clock, as the usage source stamps a new
//! observation time. The logins are invented (`work`, `spare`) and the
//! figures synthetic. The tests pin no wording, timer or retry count.
//!
//! Two orders are run. The issue's log reads 62%, then five failed
//! re-reads, then 72%, then 72% again for 17 cycles, so the rise spans the
//! failures (`the_logged_incident_...`). The maintainer's correction puts
//! both good points before the failures (`repeats_after_failed_rereads_...`).
//!
//! The tests run at the default `--interval` of 600 seconds, as the
//! incident did (it passed no `--interval`). The good points are six or
//! seven minutes apart, less than one interval, so the series rate has none
//! when the first reading after the failures is taken. The repeats are added
//! to the series as before, and once they stretch it to one interval its
//! one-interval projection reaches 82% at most: the logged order swaps on the
//! rise across the failures. With both good points before the failures
//! there is no rise across them, so that order swaps on the series rate at
//! `--interval 300` and keeps the login at the default. Near the line, the
//! series' own projection decides first (`a_repeat_near_the_line_...`).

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
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;

/// The default `--interval`, which the incident ran with.
const INTERVAL: i64 = 600;
const SESSION_AT: u8 = 95;
const WEEK: f64 = 15.0;
/// The seconds between the two good points when both come before the
/// failures.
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

lane!(logged);
lane!(again);
lane!(incident);
lane!(incident_default);
lane!(flat);
lane!(changed);
lane!(changed_high);
lane!(ahead);
lane!(near_line);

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

/// `$lane` with `spare` at 0% and 65%, whose live re-reads answer
/// `answers` in turn (the last repeats), confirmed by `$confirm`. Returns
/// the environment and the context.
macro_rules! start {
    ($lane:ident, $answers:expr, $confirm:expr) => {{
        *$lane::OTHERS.lock().unwrap() = vec![("spare", rd(0.0, 65.0, None))];
        *$lane::REREAD.lock().unwrap() = $answers;
        let e = env();
        let c = setup(&e, $lane::clock, $lane::measure, stamped!($lane), $confirm);
        (e, c)
    }};
}

/// Runs one cycle of `$lane` on `$c` at clock `$at`, the live probe `$live`.
macro_rules! cycle {
    ($lane:ident, $c:expr, $at:expr, $live:expr) => {{
        $lane::CLOCK.store($at, Ordering::SeqCst);
        *$lane::LIVE.lock().unwrap() = vec![$live];
        run_cycle(&mut $c, Mode::Watch).unwrap()
    }};
}

/// [`FAILED`] failures, then `answers`.
fn after_failures(answers: &[Probed]) -> Vec<Probed> {
    let mut all = vec![Probed::failed(); FAILED];
    all.extend_from_slice(answers);
    all
}

/// Runs the good direct points `goods` (`GAP` apart, the last at the
/// returned `t1`) with `--interval` `$interval` ([`INTERVAL`] when not
/// given), then up to [`CYCLES`] cycles a minute apart with the cached
/// reading still at the last good figure from `t1`. The live re-reads
/// answer [`FAILED`] failures, then `answers` stamped with the clock.
/// Returns the environment, `t1` and the cycle that swapped, if any.
macro_rules! run {
    ($lane:ident, $goods:expr, $answers:expr) => {
        run!($lane, $goods, $answers, INTERVAL)
    };
    ($lane:ident, $goods:expr, $answers:expr, $interval:expr) => {{
        let (e, mut c) = start!($lane, after_failures($answers), $lane::confirm);
        c.settings.interval = $interval as u64;
        let goods: &[f64] = $goods;
        let last = *goods.last().unwrap();
        let t0 = now();
        let t1 = t0 + GAP * (goods.len() as i64 - 1);
        for (i, s) in goods.iter().enumerate() {
            let got = cycle!($lane, c, t0 + GAP * i as i64, Live::Direct(*s, WEEK));
            assert_ne!(got, CycleOutcome::Swapped, "good point {i}: {}", log_of(&e));
        }
        let swapped = (1..=CYCLES).find(|k| {
            let live = Live::Passive(last, WEEK, k * CYCLE);
            cycle!($lane, c, t1 + k * CYCLE, live) == CycleOutcome::Swapped
        });
        (e, t1, swapped)
    }};
}

/// The cycle after the last point at 72% whose projection to the clock, at
/// the rate of `rise` points in `span` seconds, first reaches
/// `--session-at`. In the runs that use it the series' own one-interval
/// projection stays well below the line, so this projection decides.
fn first_reaching(rise: f64, span: i64) -> i64 {
    let rate = rise / span as f64;
    (1..=CYCLES)
        .find(|k| 72.0 + rate * (k * CYCLE) as f64 >= f64::from(SESSION_AT))
        .unwrap()
}

/// Runs the incident in the order the issue logged it on `$lane`: 62%
/// direct; cycles whose cached reading stays at 62% and whose re-reads fail
/// [`FAILED`] times; then 72% direct, seven minutes after 62%; then up to
/// [`CYCLES`] cycles a minute apart whose cached reading stays at 72% and
/// whose re-reads answer `answers` stamped with the clock. `$before` and
/// `$after` replace 62% and 72% when given. Returns the environment, the
/// seconds from the first reading to the second, and the cycle after the
/// second that swapped, if any.
macro_rules! logged {
    ($lane:ident, $answers:expr) => {
        logged!($lane, 62.0, 72.0, $answers)
    };
    ($lane:ident, $before:expr, $after:expr, $answers:expr) => {{
        let (e, mut c) = start!($lane, after_failures($answers), $lane::confirm);
        let t0 = now();
        let got = cycle!($lane, c, t0, Live::Direct($before, WEEK));
        assert_ne!(got, CycleOutcome::Swapped, "{}", log_of(&e));
        // The cached reading is frozen from the second of these cycles.
        for k in 1..=FAILED as i64 + 1 {
            let live = Live::Passive($before, WEEK, k * CYCLE);
            let got = cycle!($lane, c, t0 + k * CYCLE, live);
            assert_ne!(got, CycleOutcome::Swapped, "{}", log_of(&e));
        }
        assert_eq!($lane::live_calls(), FAILED, "{}", log_of(&e));
        let t72 = t0 + (FAILED as i64 + 2) * CYCLE;
        let got = cycle!($lane, c, t72, Live::Direct($after, WEEK));
        assert_ne!(got, CycleOutcome::Swapped, "{}", log_of(&e));
        let swapped = (1..=CYCLES).find(|k| {
            let live = Live::Passive($after, WEEK, k * CYCLE);
            cycle!($lane, c, t72 + k * CYCLE, live) == CycleOutcome::Swapped
        });
        (e, t72 - t0, swapped)
    }};
}

/// The incident in the order the issue logged it, at the default
/// `--interval`: 62%, five failed re-reads, 72% seven minutes after 62%,
/// then re-reads that answer 72% with new observation times. The first
/// reading after the failures carries the rise; its repeats are noted as
/// before but are not fresh evidence, and the cycle swaps by the one whose
/// projection from the first 72% at the rise across the failures reaches
/// `--session-at`. The two points are less than one interval apart, so only
/// that rise gives the rate. Without the rule each repeat is a fresh point,
/// 62% leaves the series and no cycle swaps.
#[test]
fn the_logged_incident_swaps_when_the_projection_reaches_the_line() {
    let (e, span, swapped) = logged!(logged, &[rd(72.0, WEEK, None)]);
    let log = log_of(&e);
    assert!(logged::live_calls() > FAILED, "no re-read answered: {log}");
    assert_eq!(swapped, Some(first_reaching(10.0, span)), "{log}");
}

/// A live re-read that fails again while the repeats are held does not end
/// the rule. The projection still runs from the first 72% reading at the
/// rise from 62%, and the cycle swaps when the logged order does.
#[test]
fn a_failed_reread_among_the_repeats_keeps_the_rise() {
    let mut answers = vec![rd(72.0, WEEK, None); 2];
    answers.extend([Probed::failed(), rd(72.0, WEEK, None)]);
    let (e, span, swapped) = logged!(again, &answers);
    let log = log_of(&e);
    let failed = fresh_msg::answered(&work(), Source::Direct, &Probed::failed());
    assert_eq!(log.matches(&failed).count(), FAILED + 1, "{log}");
    assert_eq!(swapped, Some(first_reaching(10.0, span)), "{log}");
}

/// Both good points before the failures: 62% then 72% `GAP` apart, five
/// failed re-reads, then direct re-reads that answer 72% with new
/// observation times. The first reading after the failures repeats 72%, so
/// there is no rise across them, and the repeats run at the series rate,
/// which needs points one interval apart. With `--interval 300` the cycle
/// swaps when the projection reaches the line; without the rule each answer
/// is a fresh point, the rise leaves the series and no cycle swaps. At the
/// default `--interval` the two points give no rate, and the login is kept.
#[test]
fn repeats_after_failed_rereads_swap_when_the_projection_reaches_the_line() {
    let answers = &[rd(72.0, WEEK, None)];
    let (e, t1, swapped) = run!(incident, &[62.0, 72.0], answers, 300);
    let log = log_of(&e);
    assert!(
        incident::live_calls() > FAILED,
        "no re-read answered: {log}"
    );
    let first = first_reaching(10.0, GAP);
    assert_eq!(swapped, Some(first), "{log}");
    // The re-read lines name the source and what it returned.
    let swap_at = t1 + first * CYCLE;
    for p in [Probed::failed(), rd(72.0, WEEK, Some(swap_at))] {
        let line = fresh_msg::answered(&work(), Source::Direct, &p);
        assert!(log.contains(&line), "{line}: {log}");
    }

    let (e, _, swapped) = run!(incident_default, &[62.0, 72.0], answers);
    let log = log_of(&e);
    let calls = incident_default::live_calls();
    assert!(calls > FAILED, "no re-read answered: {log}");
    assert_eq!(swapped, None, "{log}");
}

/// The same repeats when the series did not rise before the gap, and the
/// first reading after it repeats the last: decided as today, so the login
/// is kept.
#[test]
fn repeats_after_failed_rereads_with_no_rise_make_no_swap() {
    let (e, _, swapped) = run!(flat, &[72.0, 72.0], &[rd(72.0, WEEK, None)]);
    let log = log_of(&e);
    assert!(flat::live_calls() > FAILED, "no re-read answered: {log}");
    assert_eq!(swapped, None, "{log}");
}

/// The first changed figure after the gap is decided on in the cycle that
/// read it: one at the line swaps there. One below the line keeps the login
/// and bridges the gap, so its own repeats would be repeats (as in the
/// logged incident); a later figure that differs from it ends the rule, and
/// that figure's repeats are fresh points again, so no cycle swaps.
#[test]
fn a_changed_figure_after_failed_rereads_is_decided_on() {
    let (e, _, swapped) = run!(changed_high, &[62.0, 72.0], &[rd(96.0, WEEK, None)]);
    let log = log_of(&e);
    assert!(swapped.is_some(), "{log}");
    assert_eq!(changed_high::live_calls(), FAILED + 1, "{log}");

    let answers = [rd(80.0, WEEK, None), rd(81.0, WEEK, None)];
    let (e, _, swapped) = run!(changed, &[62.0, 72.0], &answers);
    let log = log_of(&e);
    assert!(changed::live_calls() > FAILED + 2, "{log}");
    assert_eq!(swapped, None, "{log}");
}

/// From this clock on, `ahead`'s target confirmation answers; before it, it
/// fails, as on HTTP 429.
static CONFIRM_FROM: AtomicI64 = AtomicI64::new(i64::MAX);

fn confirm_late(c: &Ctx, who: &ProfileName, left: Duration) -> (Probed, Option<ProbeLabel>) {
    if ahead::clock() < CONFIRM_FROM.load(Ordering::SeqCst) {
        return (Probed::failed(), None);
    }
    ahead::confirm(c, who, left)
}

/// Within one interval of the last point, a repeat is decided on the larger
/// of its projection to the clock and the projection one interval ahead.
/// At the default `--interval` of 600 s, 62% at 0 s and 90% at 1200 s: the
/// swap the one-interval projection gives at 1200 s is not made, because the
/// target's confirmation fails. The live re-read fails at 1260 s, where the
/// held readings cross the line within the look-ahead (issue #4151) but the
/// confirmation still fails, and answers 90% at 1320 s. The projection to the clock is 92.8%, below the line; one
/// interval ahead it is 100%, so the cycle swaps.
#[test]
fn a_repeat_takes_the_larger_projection() {
    let answers = vec![Probed::failed(), rd(90.0, WEEK, None)];
    let (e, mut c) = start!(ahead, answers, confirm_late);
    let t0 = now();
    CONFIRM_FROM.store(t0 + 1320, Ordering::SeqCst);
    assert_ne!(
        cycle!(ahead, c, t0, Live::Direct(62.0, WEEK)),
        CycleOutcome::Swapped
    );
    let got = cycle!(ahead, c, t0 + 1200, Live::Direct(90.0, WEEK));
    assert_ne!(got, CycleOutcome::Swapped, "{}", log_of(&e));
    // The cached reading was written before the 90% point, so it is read
    // again.
    let cached = |at: i64| Live::Passive(90.0, WEEK, at - (t0 + 1140));
    let got = cycle!(ahead, c, t0 + 1260, cached(t0 + 1260));
    assert_ne!(got, CycleOutcome::Swapped, "{}", log_of(&e));
    assert_eq!(ahead::live_calls(), 1, "{}", log_of(&e));
    let got = cycle!(ahead, c, t0 + 1320, cached(t0 + 1320));
    let log = log_of(&e);
    assert_eq!(ahead::live_calls(), 2, "{log}");
    assert_eq!(got, CycleOutcome::Swapped, "{log}");
    assert!(log.contains("reason=projected"), "{log}");
}

/// Near the line, a repeat is never decided below the decision the series
/// gives without the rule. At the default `--interval`: 75%, five failed
/// re-reads, 85% seven minutes later, then repeats of 85%. The repeats are
/// added to the series as before, so in the cycle 180 s after the 85%
/// reading the series runs from 75% to the third 85% over one interval, and
/// the projection one interval ahead is 95%: that cycle swaps, as it does
/// without the rule. The projection to the clock is then about 89.3%.
/// Were the repeats left out of the series, the one-interval projection
/// would have no rate and the swap would come 420 s after the 85% reading.
#[test]
fn a_repeat_near_the_line_swaps_no_later_than_without_the_rule() {
    let (e, span, swapped) = logged!(near_line, 75.0, 85.0, &[rd(85.0, WEEK, None)]);
    let log = log_of(&e);
    assert_eq!(span, 420, "{log}");
    assert_eq!(swapped, Some(180 / CYCLE), "{log}");
    assert!(log.contains("reason=projected"), "{log}");
}
