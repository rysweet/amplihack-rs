//! Issue #2211: live reading freshness and the projected swap, in real
//! cycles.
//!
//! The swap, journal, ledger and log are the real ones, under a temporary
//! HOME and profile root (`tests_swap::env()`: `work` live, `spare` stored).
//! The credential files there are fakes that hold no real token. Probing is
//! stubbed with `Ctx::measure`, which calls the real decision
//! (`decide_measured`); the live re-read is stubbed with `Ctx::reread_live`
//! (and the target re-read with `Ctx::reread`), which records each name it
//! is asked to read. No test reads a real login,
//! starts `claude`, uses the network or touches the developer's HOME.
//!
//! Time is synthetic: `Ctx::now` is set to a per-test static clock, seeded
//! once from the real clock and moved forward by [`INTERVAL`] seconds per
//! cycle by the test itself. A test can also make the measurement take time
//! (`MEASURE_SECS`), so the live step and the target gate run on a later
//! clock than `measured_at`, as they do in production. Rates and ages come
//! only from those synthetic timestamps; there is no sleep, no `Instant`
//! wait and no wall-clock window.
//!
//! Every test has its own statics (via [`lane!`]), since tests run on
//! parallel threads. Settings follow the 9 Nov rotator: `--interval 120
//! --session-at 70 --margin 5`.

use super::super::cycle::{Ctx, CycleOutcome, Mode, run_cycle};
use super::super::decide::Probed;
use super::super::decide::target::NoMove;
use super::super::fresh::live::{Basis, FROZEN_CYCLES};
use super::super::fresh_msg;
use super::super::tests_issue_1870::{exh, rd};
use super::super::tests_revalidate_cause::{ctx_with, log_of};
use super::super::tests_swap::{Env, env, ino_at};
use crate::commands::profile::auto_switch::kit::now;
use crate::commands::profile::name::ProfileName;

/// `--interval` in these tests, and the clock step between cycles.
const INTERVAL: i64 = 120;

/// What the live probe returns in one cycle.
#[derive(Clone)]
pub(super) enum Live {
    /// A direct read made this cycle: no `observed_at`.
    Direct(f64, f64),
    /// A passive reading taken `age` seconds before the cycle's clock.
    Passive(f64, f64, i64),
    /// The probe failed.
    Failed,
}

/// One test's statics and its stub functions. A test fills `LIVE` (one
/// entry per cycle; the last repeats), `OTHERS` (the candidates' probes,
/// also returned by their direct confirmation) and `REREAD` (live re-read
/// results in call order; the last repeats; empty means a failed read), and
/// may set `MEASURE_SECS` (how long each measurement takes on the clock).
macro_rules! lane {
    ($m:ident) => {
        // Not every test uses every stub of its lane.
        #[allow(dead_code)]
        mod $m {
            use super::super::super::cycle::Ctx;
            use super::super::super::decide::Probed;
            use super::super::super::observe::{Measurement, Snap, decide_measured};
            use super::super::super::tests_issue_1870::rd;
            use super::super::super::tests_revalidate_cause::probes_for;
            use super::Live;
            use crate::commands::profile::ProfileError;
            use crate::commands::profile::name::ProfileName;
            use std::sync::Mutex;
            use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};
            use std::time::Duration;

            pub static CLOCK: AtomicI64 = AtomicI64::new(0);
            pub static STEP: AtomicUsize = AtomicUsize::new(0);
            pub static LIVE: Mutex<Vec<Live>> = Mutex::new(Vec::new());
            pub static OTHERS: Mutex<Vec<(&'static str, Probed)>> = Mutex::new(Vec::new());
            pub static REREAD: Mutex<Vec<Probed>> = Mutex::new(Vec::new());
            pub static CALLS: Mutex<Vec<String>> = Mutex::new(Vec::new());
            pub static TARGET_CALLS: Mutex<Vec<String>> = Mutex::new(Vec::new());
            /// Seconds each measurement takes: the clock moves on by this
            /// much after `measured_at` is taken.
            pub static MEASURE_SECS: AtomicI64 = AtomicI64::new(0);
            /// Whether the context was read-only during the last re-read.
            pub static READ_ONLY: AtomicBool = AtomicBool::new(false);
            /// When the live probe's session window resets, epoch seconds;
            /// 0 for a probe that gives no reset time.
            pub static RESET: AtomicI64 = AtomicI64::new(0);

            pub fn clock() -> i64 {
                CLOCK.load(Ordering::SeqCst)
            }

            pub fn measure(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
                let at = (ctx.now)();
                let i = STEP.fetch_add(1, Ordering::SeqCst);
                let script = LIVE.lock().unwrap().clone();
                let step = script
                    .get(i)
                    .or(script.last())
                    .cloned()
                    .unwrap_or(Live::Failed);
                let live = match step {
                    Live::Direct(s, w) => rd(s, w, None),
                    Live::Passive(s, w, age) => {
                        let mut p = rd(s, w, Some(at - age));
                        p.passive = true;
                        p
                    }
                    Live::Failed => Probed::failed(),
                };
                let live = super::in_window(live, RESET.load(Ordering::SeqCst));
                let table = OTHERS.lock().unwrap().clone();
                let probes = probes_for(snap, &table);
                let decided = decide_measured(ctx, snap, live, probes, at);
                CLOCK.fetch_add(MEASURE_SECS.load(Ordering::SeqCst), Ordering::SeqCst);
                decided
            }

            pub fn reread(
                c: &Ctx,
                who: &ProfileName,
                left: Duration,
            ) -> (
                Probed,
                Option<crate::commands::profile::rotate::measure::ProbeLabel>,
            ) {
                fn hook_body(ctx: &Ctx, name: &ProfileName, _: Duration) -> Probed {
                    READ_ONLY.store(ctx.read_only, Ordering::SeqCst);
                    let mut calls = CALLS.lock().unwrap();
                    calls.push(name.to_string());
                    let nth = calls.len() - 1;
                    let queue = REREAD.lock().unwrap();
                    queue
                        .get(nth)
                        .or(queue.last())
                        .cloned()
                        .unwrap_or_else(Probed::failed)
                }
                (hook_body(c, who, left), None)
            }

            pub fn confirm(
                _: &Ctx,
                name: &ProfileName,
                _: Duration,
            ) -> (
                Probed,
                Option<crate::commands::profile::rotate::measure::ProbeLabel>,
            ) {
                TARGET_CALLS.lock().unwrap().push(name.to_string());
                let mut p = OTHERS
                    .lock()
                    .unwrap()
                    .iter()
                    .find(|(n, _)| *n == name.as_str())
                    .map(|(_, p)| p.clone())
                    .unwrap_or_else(Probed::failed);
                p.observed_at = None;
                p.passive = false;
                (p, None)
            }

            pub fn calls() -> Vec<String> {
                CALLS.lock().unwrap().clone()
            }

            /// The re-reads of the live login (`work`) only.
            pub fn live_calls() -> usize {
                calls().iter().filter(|n| n.as_str() == "work").count()
            }
        }
    };
}

/// A context for `e` on the synthetic `clock`, with `--interval 120
/// --session-at 70 --margin 5`, the stubbed measurement and, when `reread`
/// is set, the stubbed live re-read. Target confirmation has a separate
/// callback so it cannot consume the live re-read script.
fn ctx(
    e: &Env,
    clock: fn() -> i64,
    measure: super::super::cycle::MeasureFn,
    reread: Option<super::super::fresh::RereadFn>,
    confirm: super::super::fresh::RereadFn,
) -> Ctx {
    let mut c = ctx_with(e, measure);
    c.reread = Some(confirm);
    c.reread_live = reread;
    c.now = clock;
    c.settings.interval = INTERVAL as u64;
    c.settings.session_at = 70;
    c.settings.margin = 5;
    c
}

/// Runs one watch cycle, then moves `clock` on by one interval.
fn step(c: &mut Ctx, clock: &std::sync::atomic::AtomicI64) -> CycleOutcome {
    let got = run_cycle(c, Mode::Watch).unwrap();
    clock.fetch_add(INTERVAL, std::sync::atomic::Ordering::SeqCst);
    got
}

fn seed(clock: &std::sync::atomic::AtomicI64) {
    clock.store(now(), std::sync::atomic::Ordering::SeqCst);
}

/// Completed swaps: log lines `<time> swap <from>-><to> ...`. Not every
/// line with the word: `held after last swap` and the home key's `a swap
/// changes nothing` are stays.
fn swaps(log: &str) -> usize {
    log.lines()
        .filter(|l| {
            l.split_once(' ')
                .is_some_and(|(_, rest)| rest.starts_with("swap "))
        })
        .count()
}

const STALE: &str = "stale live reading; re-read";
const FAILED: &str = "reread: work failed; treated as unknown";

fn stale_lines(log: &str) -> usize {
    log.lines().filter(|l| l.ends_with(STALE)).count()
}

/// `spare` with room: headroom 60, so `work` at 63% gains 23 (below the
/// default `--upgrade-margin` 30) and an upgrade never stands in for the
/// projected swap.
fn spare_room() -> Vec<(&'static str, Probed)> {
    vec![
        ("spare", rd(0.0, 40.0, None)),
        ("work", rd(0.0, 40.0, None)),
    ]
}

fn spare_full() -> Vec<(&'static str, Probed)> {
    vec![("spare", exh(100.0, 100.0))]
}

fn set<T: Clone>(m: &std::sync::Mutex<Vec<T>>, v: &[T]) {
    *m.lock().unwrap() = v.to_vec();
}

/// `p` with its session window resetting at `resets`; unchanged for 0 or
/// a probe with no session window.
fn in_window(mut p: Probed, resets: i64) -> Probed {
    if resets != 0
        && let Some(w) = p.windows.session.as_mut()
    {
        w.resets_at = Some(resets);
    }
    p
}

/// Removes the API key the test home holds, as `tests_revalidate` does for
/// its failed-probe swaps. The key would fail the probe of every login once
/// live, so the home-key rule (`damp::keep_for_home_key`) turns a swap made
/// only because the live probe failed into a stay.
fn take_key_from_home(e: &Env) {
    use super::super::tests_swap::{json, private};
    let path = e.home.join(".claude.json");
    let mut home = json(&path);
    home.as_object_mut().unwrap().remove("primaryApiKey");
    private(&path, &home.to_string());
}

// --- (a) A frozen cached reading is read again on the third identical cycle

/// A cached (status-line) reading taken 5 s before the cycle's clock: the
/// status line keeps writing, so its observation time keeps moving.
fn cached(session: f64, week: f64) -> Live {
    Live::Passive(session, week, 5)
}

lane!(la);

#[test]
fn a_a_frozen_live_reading_is_read_again_and_decided_on_the_fresh_value() {
    // The status line keeps rewriting 40% with a new observation time while
    // the login's use has risen to 80%: the cache is frozen.
    let e = env();
    seed(&la::CLOCK);
    set(&la::LIVE, &[cached(40.0, 20.0)]);
    set(&la::OTHERS, &spare_room());
    set(&la::REREAD, &[rd(80.0, 20.0, None)]);
    let mut c = ctx(&e, la::clock, la::measure, Some(la::reread), la::confirm);
    assert_eq!(step(&mut c, &la::CLOCK), CycleOutcome::Stayed);
    assert_eq!(step(&mut c, &la::CLOCK), CycleOutcome::Stayed);
    assert_eq!(la::live_calls(), 0, "two identical readings are not frozen");
    let got = step(&mut c, &la::CLOCK);
    let log = log_of(&e);
    assert_eq!(la::live_calls(), 1, "the third identical reading: {log}");
    assert_eq!(stale_lines(&log), 1, "{log}");
    assert_eq!(got, CycleOutcome::Swapped, "decided on s=80%: {log}");
    assert_eq!(ino_at(&e.live()), Some(e.t), "spare's login is live");
    assert!(log.contains("reason=threshold"), "{log}");
    assert!(
        log.find(STALE) < log.find(" swap work->spare "),
        "the re-read comes before the swap:\n{log}"
    );
}

// --- (a') A re-read that returns the same value is true; the count restarts -

lane!(lb);

#[test]
fn a2_a_reread_with_the_same_value_is_accepted_and_the_count_restarts() {
    // A cached 40% that the re-read confirms: the count restarts, and the
    // cache, still unchanged, is read again two cycles later.
    let e = env();
    seed(&lb::CLOCK);
    set(&lb::LIVE, &[cached(40.0, 20.0)]);
    set(&lb::OTHERS, &spare_room());
    set(&lb::REREAD, &[rd(40.0, 20.0, None)]);
    let mut c = ctx(&e, lb::clock, lb::measure, Some(lb::reread), lb::confirm);
    for _ in 0..3 {
        assert_eq!(step(&mut c, &lb::CLOCK), CycleOutcome::Stayed);
    }
    assert_eq!(lb::live_calls(), 1, "re-read on cycle 3");
    step(&mut c, &lb::CLOCK);
    assert_eq!(lb::live_calls(), 1, "cycle 4: one unchanged cycle since");
    step(&mut c, &lb::CLOCK);
    assert_eq!(lb::live_calls(), 2, "cycle 5: two unchanged cycles since");
    let log = log_of(&e);
    assert_eq!(stale_lines(&log), 2, "{log}");
    assert_eq!(swaps(&log), 0, "{log}");
}

// --- Crusty round 8: an identical direct reading is never frozen -----------

lane!(ldd);

#[test]
fn a4_an_identical_direct_reading_is_never_read_again_or_substituted() {
    // An idle login whose status line is not being written: the cache ages
    // out and every cycle reads it directly, with the same figures. 66% is
    // inside the margin band (70 - 5), and every re-read would fail: before
    // the passive gate, cycle 3 re-read it, the failed re-read left it still
    // stale, and the 66% was substituted to 70%, a `projected` swap on one
    // failure of a redundant read. A direct reading is current, so it is
    // never re-read, never substituted, and the cycle decides on it.
    let e = env();
    seed(&ldd::CLOCK);
    set(&ldd::LIVE, &[Live::Direct(66.0, 20.0)]);
    set(&ldd::OTHERS, &spare_room());
    set(&ldd::REREAD, &[]);
    let mut c = ctx(
        &e,
        ldd::clock,
        ldd::measure,
        Some(ldd::reread),
        ldd::confirm,
    );
    for i in 1..=6 {
        assert_eq!(step(&mut c, &ldd::CLOCK), CycleOutcome::Stayed, "cycle {i}");
        assert_eq!(c.live_outlook, None, "cycle {i}: no outlook");
        assert_eq!(c.live_series.unchanged(), 0, "cycle {i}: direct, no count");
    }
    let log = log_of(&e);
    assert_eq!(ldd::live_calls(), 0, "never re-read: {log}");
    assert_eq!(stale_lines(&log), 0, "{log}");
    assert!(!log.contains(FAILED), "{log}");
    assert_eq!(swaps(&log), 0, "{log}");
    assert!(!log.contains("reason=projected"), "{log}");
    assert_eq!(c.failed_live, 0, "no failed probe was counted");
}

lane!(ldc);

#[test]
fn a5_a_direct_reading_restarts_the_frozen_count_of_the_cache() {
    // Cached, cached, then direct (the cache aged out for one cycle), then
    // cached again, all at 66%. The direct reading shows the figures are
    // current, so the next cached one starts a new count: it is read again
    // only on the second cached cycle after the direct one, never at once.
    let e = env();
    seed(&ldc::CLOCK);
    let at66 = cached(66.0, 20.0);
    set(
        &ldc::LIVE,
        &[at66.clone(), at66.clone(), Live::Direct(66.0, 20.0), at66],
    );
    set(&ldc::OTHERS, &spare_room());
    set(&ldc::REREAD, &[rd(66.0, 20.0, None)]);
    let mut c = ctx(
        &e,
        ldc::clock,
        ldc::measure,
        Some(ldc::reread),
        ldc::confirm,
    );
    for _ in 0..3 {
        assert_eq!(step(&mut c, &ldc::CLOCK), CycleOutcome::Stayed);
    }
    assert_eq!(
        c.live_series.unchanged(),
        0,
        "the direct reading restarts it"
    );
    assert_eq!(step(&mut c, &ldc::CLOCK), CycleOutcome::Stayed);
    assert_eq!(ldc::live_calls(), 0, "cycle 4: one cached cycle since");
    assert_eq!(step(&mut c, &ldc::CLOCK), CycleOutcome::Stayed);
    let log = log_of(&e);
    assert_eq!(ldc::live_calls(), 1, "cycle 5: frozen, read again: {log}");
    assert_eq!(swaps(&log), 0, "the re-read confirmed 66%: {log}");
}

// --- A session of 0% is never frozen ---------------------------------------

lane!(lz);

#[test]
fn a3_an_idle_login_at_zero_percent_is_never_read_again() {
    let e = env();
    seed(&lz::CLOCK);
    // Cached, so only the 0% keeps it from being frozen.
    set(&lz::LIVE, &[cached(0.0, 20.0)]);
    set(&lz::OTHERS, &spare_room());
    let mut c = ctx(&e, lz::clock, lz::measure, Some(lz::reread), lz::confirm);
    for _ in 0..5 {
        assert_eq!(step(&mut c, &lz::CLOCK), CycleOutcome::Stayed);
    }
    let log = log_of(&e);
    assert_eq!(lz::live_calls(), 0, "{log}");
    assert_eq!(stale_lines(&log), 0, "{log}");
}

// --- (b) A rising rate swaps before the threshold --------------------------

lane!(lr);

#[test]
fn b_a_rising_rate_swaps_with_reason_projected_before_the_threshold() {
    let e = env();
    seed(&lr::CLOCK);
    set(
        &lr::LIVE,
        &[Live::Direct(50.0, 41.0), Live::Direct(63.0, 41.0)],
    );
    set(&lr::OTHERS, &spare_room());
    let mut c = ctx(&e, lr::clock, lr::measure, Some(lr::reread), lr::confirm);
    assert_eq!(step(&mut c, &lr::CLOCK), CycleOutcome::Stayed);
    let got = step(&mut c, &lr::CLOCK);
    let log = log_of(&e);
    assert_eq!(
        got,
        CycleOutcome::Swapped,
        "63 + 13 = 76 >= 70, and revalidation keeps it: {log}"
    );
    assert_eq!(ino_at(&e.live()), Some(e.t), "spare's login is live");
    assert!(
        log.contains("swap work->spare live s=63% w=41% target s=0% w=40% reason=projected"),
        "the swap line shows the measured figures:\n{log}"
    );
    assert!(
        log.contains(" cycle live=work work:s=63%,w=41%"),
        "the cycle line keeps the real reading:\n{log}"
    );
    assert_eq!(
        lr::live_calls(),
        0,
        "a moving, fresh reading is not re-read"
    );
    assert_eq!(stale_lines(&log), 0, "{log}");
    let l = e.rs.load_ledger().unwrap().unwrap();
    assert_eq!(l.live.as_deref(), Some("spare"), "the ledger records it");
}

// --- (b') The hold does not block a projected swap --------------------------

lane!(lh);

#[test]
fn b2_a_projected_swap_is_not_held() {
    let e = env();
    seed(&lh::CLOCK);
    let mut l = e.rs.load_ledger().unwrap().unwrap();
    l.swapped_at = Some(lh::clock() - 10);
    e.rs.save_ledger(&l).unwrap();
    set(
        &lh::LIVE,
        &[Live::Direct(50.0, 41.0), Live::Direct(63.0, 41.0)],
    );
    set(&lh::OTHERS, &spare_room());
    let mut c = ctx(&e, lh::clock, lh::measure, Some(lh::reread), lh::confirm);
    c.settings.hold = 3600;
    step(&mut c, &lh::CLOCK);
    let got = step(&mut c, &lh::CLOCK);
    let log = log_of(&e);
    assert_eq!(got, CycleOutcome::Swapped, "{log}");
    assert!(log.contains("reason=projected"), "{log}");
}

lane!(lw);

/// Issue #2910 (AC3): the week ceiling holds for a projected swap too. The
/// only login with room is at week 98, above `--target-week-max` 95, so the
/// projection moves nothing and the no-target line counts it as above the
/// ceiling.
#[test]
fn b3_a_projected_swap_never_goes_to_a_login_above_the_week_ceiling() {
    let e = env();
    seed(&lw::CLOCK);
    set(
        &lw::LIVE,
        &[Live::Direct(50.0, 41.0), Live::Direct(63.0, 41.0)],
    );
    set(
        &lw::OTHERS,
        &[
            ("spare", rd(0.0, 98.0, None)),
            ("work", rd(0.0, 40.0, None)),
        ],
    );
    let mut c = ctx(&e, lw::clock, lw::measure, Some(lw::reread), lw::confirm);
    step(&mut c, &lw::CLOCK);
    let got = step(&mut c, &lw::CLOCK);
    let log = log_of(&e);
    assert_ne!(got, CycleOutcome::Swapped, "{log}");
    assert_eq!(swaps(&log), 0, "{log}");
    assert_eq!(ino_at(&e.live()), Some(e.l), "work's login stays live");
    assert!(log.contains("1 above week ceiling 95%"), "{log}");
}

// --- (c) A steady low rate does not swap ------------------------------------

lane!(ll);

#[test]
fn c_a_steady_low_rate_stays() {
    let e = env();
    seed(&ll::CLOCK);
    set(
        &ll::LIVE,
        &[Live::Direct(20.0, 20.0), Live::Direct(22.0, 20.0)],
    );
    set(&ll::OTHERS, &spare_room());
    let mut c = ctx(&e, ll::clock, ll::measure, Some(ll::reread), ll::confirm);
    assert_eq!(step(&mut c, &ll::CLOCK), CycleOutcome::Stayed);
    assert_eq!(step(&mut c, &ll::CLOCK), CycleOutcome::Stayed);
    let log = log_of(&e);
    assert_eq!(swaps(&log), 0, "22 + 2 = 24 < 70: {log}");
    assert!(!log.contains("projected"), "{log}");
    assert_eq!(ll::live_calls(), 0, "{log}");
}

// --- (d) A failed live probe near the threshold is never a stay ------------

lane!(ld);

#[test]
fn d_a_failed_probe_near_the_threshold_swaps_with_reason_projected() {
    let e = env();
    take_key_from_home(&e);
    seed(&ld::CLOCK);
    // One point at 66% (no rate): near, since 66 >= 70 - 5.
    set(&ld::LIVE, &[Live::Direct(66.0, 41.0), Live::Failed]);
    set(&ld::OTHERS, &spare_room());
    let mut c = ctx(&e, ld::clock, ld::measure, Some(ld::reread), ld::confirm);
    assert_eq!(step(&mut c, &ld::CLOCK), CycleOutcome::Stayed);
    let got = step(&mut c, &ld::CLOCK);
    let log = log_of(&e);
    assert_eq!(got, CycleOutcome::Swapped, "not a damped stay: {log}");
    assert!(log.contains("swap work->spare "), "{log}");
    assert!(log.contains("reason=projected"), "{log}");
}

lane!(ldn);

#[test]
fn d2_a_failed_probe_far_from_the_threshold_keeps_failed_probe_damping() {
    let e = env();
    seed(&ldn::CLOCK);
    set(&ldn::LIVE, &[Live::Direct(30.0, 20.0), Live::Failed]);
    set(&ldn::OTHERS, &spare_room());
    let mut c = ctx(
        &e,
        ldn::clock,
        ldn::measure,
        Some(ldn::reread),
        ldn::confirm,
    );
    step(&mut c, &ldn::CLOCK);
    let got = step(&mut c, &ldn::CLOCK);
    let log = log_of(&e);
    assert_eq!(swaps(&log), 0, "{log}");
    assert_ne!(got, CycleOutcome::Swapped, "{log}");
    assert!(!log.contains("projected"), "{log}");
}

lane!(lde);

#[test]
fn d3_a_failed_first_probe_with_no_series_keeps_failed_probe_damping() {
    let e = env();
    seed(&lde::CLOCK);
    set(&lde::LIVE, &[Live::Failed]);
    set(&lde::OTHERS, &spare_room());
    let mut c = ctx(
        &e,
        lde::clock,
        lde::measure,
        Some(lde::reread),
        lde::confirm,
    );
    step(&mut c, &lde::CLOCK);
    let log = log_of(&e);
    assert_eq!(swaps(&log), 0, "{log}");
    assert!(!log.contains("projected"), "{log}");
}

// --- Crusty round 7: a substitution never blocks the failed-probe swap -----
//
// A failed probe means headroom 0 to the failed-probe rules, so any
// candidate with --margin of headroom was their target. The substituted 70%
// leaves `work` 30 points, so `spare` at 68% (32 points) does not beat it,
// and the outlook ALERTs. That ALERT was not to replace the failed-probe
// swap: the substitution only removes damping, and only for a target that
// beats the substituted figure.
//
// Issue #1906 (the maintainer's ruling of 11 December 01:37Z, rule 1: every
// move onto a plan login, `failed-probe` included, needs the target's
// session at or below `--session-at` minus `--margin`) holds the
// failed-probe move too, so `spare` at 68% is no target: 68 is above 70
// minus 5. Under that rule every target with session room (at or below
// 65%) has at least 35 points and beats the substituted 70% by `--margin`,
// so the case round 7 guarded can no longer arise. The test now pins that a
// failed probe never moves to `spare`, and that the cycle says why.

/// `spare` at 68%: 32 points of headroom, 2 more than 70% leaves.
fn spare_at_68() -> Vec<(&'static str, Probed)> {
    vec![
        ("spare", rd(68.0, 40.0, None)),
        ("work", rd(0.0, 40.0, None)),
    ]
}

lane!(ld4);

#[test]
fn d4_failed_probes_after_66_never_take_a_68_candidate_without_session_room() {
    let e = env();
    take_key_from_home(&e);
    seed(&ld4::CLOCK);
    set(&ld4::LIVE, &[Live::Direct(66.0, 41.0), Live::Failed]);
    set(&ld4::OTHERS, &spare_at_68());
    let mut c = ctx(
        &e,
        ld4::clock,
        ld4::measure,
        Some(ld4::reread),
        ld4::confirm,
    );
    assert_eq!(step(&mut c, &ld4::CLOCK), CycleOutcome::Stayed);
    // Failures 1 to 3, and one more: no failed-probe swap to `spare`, damped
    // or not, and the stay is for want of session room.
    for nth in 1..=4 {
        let got = step(&mut c, &ld4::CLOCK);
        let log = log_of(&e);
        assert_ne!(got, CycleOutcome::Swapped, "failure {nth}: {log}");
        assert_eq!(swaps(&log), 0, "failure {nth}: {log}");
        assert!(
            matches!(c.whys.last(), Some(Some(NoMove::NoSessionRoom { .. }))),
            "failure {nth}: {:?}",
            c.whys
        );
    }
    let log = log_of(&e);
    assert!(!log.contains("reason=failed-probe"), "{log}");
    assert!(!log.contains("ALERT: no profile has capacity"), "{log}");
}

lane!(ld5);

#[test]
fn d5_a_failed_probe_after_the_last_points_window_reset_is_damped() {
    use std::sync::atomic::Ordering;
    let e = env();
    seed(&ld5::CLOCK);
    // 66% in a window that resets before the next cycle.
    ld5::RESET.store(ld5::clock() + INTERVAL / 2, Ordering::SeqCst);
    set(&ld5::LIVE, &[Live::Direct(66.0, 41.0), Live::Failed]);
    set(&ld5::OTHERS, &spare_room());
    let mut c = ctx(
        &e,
        ld5::clock,
        ld5::measure,
        Some(ld5::reread),
        ld5::confirm,
    );
    assert_eq!(step(&mut c, &ld5::CLOCK), CycleOutcome::Stayed);
    let got = step(&mut c, &ld5::CLOCK);
    let log = log_of(&e);
    assert_eq!(basis(&c), None, "66% is not a floor in a new window: {log}");
    assert_ne!(got, CycleOutcome::Swapped, "damped: {log}");
    assert!(!log.contains("projected"), "{log}");
}

lane!(ld6);

#[test]
fn d6_a_failed_probe_a_session_window_after_the_last_point_is_damped() {
    use super::super::fresh::live::SESSION_WINDOW_SECS;
    use std::sync::atomic::Ordering;
    let e = env();
    seed(&ld6::CLOCK);
    let at1 = ld6::clock();
    set(&ld6::LIVE, &[Live::Direct(66.0, 41.0), Live::Failed]);
    set(&ld6::OTHERS, &spare_room());
    let mut c = ctx(
        &e,
        ld6::clock,
        ld6::measure,
        Some(ld6::reread),
        ld6::confirm,
    );
    assert_eq!(step(&mut c, &ld6::CLOCK), CycleOutcome::Stayed);
    // No reset time: the 66% counts for one session window at most.
    ld6::CLOCK.store(at1 + SESSION_WINDOW_SECS, Ordering::SeqCst);
    let got = step(&mut c, &ld6::CLOCK);
    let log = log_of(&e);
    assert_eq!(basis(&c), None, "{log}");
    assert_ne!(got, CycleOutcome::Swapped, "damped: {log}");
    assert!(!log.contains("projected"), "{log}");
}

lane!(ld7);

/// The near-threshold rule makes the failed-probe swap sooner; it does not
/// escape the failed-probe rules. A home key fails every login's probe once
/// live, so the early swap is a stay, as the failed-probe swap would be.
#[test]
fn d7_a_home_key_stops_the_early_failed_probe_swap_as_it_stops_the_late_one() {
    let e = env();
    seed(&ld7::CLOCK);
    set(&ld7::LIVE, &[Live::Direct(66.0, 41.0), Live::Failed]);
    set(&ld7::OTHERS, &spare_room());
    let mut c = ctx(
        &e,
        ld7::clock,
        ld7::measure,
        Some(ld7::reread),
        ld7::confirm,
    );
    assert_eq!(step(&mut c, &ld7::CLOCK), CycleOutcome::Stayed);
    let got = step(&mut c, &ld7::CLOCK);
    let log = log_of(&e);
    assert_eq!(basis(&c), Some(Basis::Substituted), "{log}");
    assert_ne!(got, CycleOutcome::Swapped, "{log}");
    assert!(
        log.contains("stay: live probe failed; home key (primaryApiKey set)"),
        "{log}"
    );
    assert_eq!(swaps(&log), 0, "{log}");
    assert_eq!(ino_at(&e.live()), Some(e.l), "work's login stays live");
}

// --- (e) An old live reading is read again ---------------------------------

lane!(le1);

#[test]
fn e1_an_old_live_reading_is_read_again_and_decided_on_the_fresh_value() {
    let e = env();
    seed(&le1::CLOCK);
    set(&le1::LIVE, &[Live::Passive(40.0, 20.0, INTERVAL + 1)]);
    set(&le1::OTHERS, &spare_room());
    set(&le1::REREAD, &[rd(80.0, 20.0, None)]);
    let mut c = ctx(
        &e,
        le1::clock,
        le1::measure,
        Some(le1::reread),
        le1::confirm,
    );
    let got = step(&mut c, &le1::CLOCK);
    let log = log_of(&e);
    assert_eq!(le1::calls(), ["work"], "one live re-read: {log}");
    assert_eq!(stale_lines(&log), 1, "{log}");
    assert_eq!(got, CycleOutcome::Swapped, "{log}");
    assert!(log.contains("reason=threshold"), "{log}");
}

lane!(le0);

#[test]
fn e1b_a_reading_exactly_one_interval_old_is_not_read_again() {
    let e = env();
    seed(&le0::CLOCK);
    set(&le0::LIVE, &[Live::Passive(40.0, 20.0, INTERVAL)]);
    set(&le0::OTHERS, &spare_room());
    set(&le0::REREAD, &[rd(80.0, 20.0, None)]);
    let mut c = ctx(
        &e,
        le0::clock,
        le0::measure,
        Some(le0::reread),
        le0::confirm,
    );
    assert_eq!(step(&mut c, &le0::CLOCK), CycleOutcome::Stayed);
    assert_eq!(le0::live_calls(), 0);
    assert_eq!(stale_lines(&log_of(&e)), 0);
}

lane!(le2);

#[test]
fn e2_an_old_reading_near_the_threshold_whose_reread_fails_swaps() {
    let e = env();
    seed(&le2::CLOCK);
    let at1 = le2::clock();
    // Cycle 1 reads 66% directly; cycle 2 sees only that same reading, now
    // older than one interval, and its re-read fails.
    set(&le2::LIVE, &[Live::Direct(66.0, 41.0)]);
    set(&le2::OTHERS, &spare_room());
    let mut c = ctx(
        &e,
        le2::clock,
        le2::measure,
        Some(le2::reread),
        le2::confirm,
    );
    assert_eq!(step(&mut c, &le2::CLOCK), CycleOutcome::Stayed);
    le2::CLOCK.store(at1 + 2 * INTERVAL, std::sync::atomic::Ordering::SeqCst);
    set(&le2::LIVE, &[Live::Passive(66.0, 41.0, 2 * INTERVAL)]);
    le2::STEP.store(0, std::sync::atomic::Ordering::SeqCst);
    let got = step(&mut c, &le2::CLOCK);
    let log = log_of(&e);
    assert_eq!(le2::live_calls(), 1, "{log}");
    // Issue #3458: the live read failed, so the login is kept.
    assert_eq!(got, CycleOutcome::Stayed, "{log}");
    assert!(
        log.contains(&fresh_msg::kept_live(&ProfileName::parse("work").unwrap())),
        "{log}"
    );
    let (stale, failed) = (log.find(STALE), log.find(FAILED));
    assert!(failed.is_some() && stale < failed, "failure logged:\n{log}");
}

// --- A substituted figure is never lower than the last known one ----------

lane!(lsf);

/// The substitution's floor (`live_fresh::step`: `at.max(last.session)
/// .max(stale)`) carries the decision only when the last known figure is above
/// `--session-at`. A stale reading that is itself at or above the threshold
/// needs a swap on its own, so `with_outlook` keeps the measured verdict and
/// the outlook is discarded. So the 95% goes into the series in cycle 1, and
/// cycle 2's stale reading sits below the threshold at 66%.
///
/// `spare` sits at 68%, under `--session-at`, so it is a login with capacity:
/// a login at or above the threshold is never a threshold target. Decided on
/// the last known 95% it has 27 points more headroom than the live login,
/// above `--margin` 5, so there is a swap. Decided on the threshold 70% it
/// has 2 more, below `--margin`, so there is no swap and no capacity to name.
///
/// Cycle 2's live re-read fails, so the held 95% never stands in for the
/// cached 66% (issue #3458). Issue #3489: the held 95% is the last reading
/// the step accepted, at or above `--session-at`, so it is high-use evidence
/// (#3413), and the cycle decides on an outlook of 95% rather than keeping
/// the login. The swap is a `projected` one on the cached 66% raised by that
/// outlook, and its line ends with the evidence.
///
/// That the rotator makes no plan-room swap onto a login at `--session-at` is
/// pinned by `choose_treats_a_login_exactly_at_session_at_as_at_its_threshold`
/// (`tests_issue_1804.rs`), the one test of that property, not by this one.
///
/// Issue #1906 changed this test's expectation: `spare` at 68% is not below
/// `--session-at` by `--margin` 5, so the projected swap the 95% makes due
/// finds no target and the cycle stays. The reason it records, no session
/// room, is the one a decision on 95% gives: decided on 70% `spare` would not
/// qualify at all.
#[test]
fn e2b_a_stale_reading_after_95_percent_is_decided_on_95_not_the_threshold() {
    let e = env();
    seed(&lsf::CLOCK);
    let at1 = lsf::clock();
    // Cycle 1 reads 95% directly and nothing has room. The ALERT is advisory
    // while the live login still has room, so the cycle stays. It puts the
    // 95% in the series as the last known figure.
    set(&lsf::LIVE, &[Live::Direct(95.0, 41.0)]);
    set(&lsf::OTHERS, &spare_full());
    let mut c = ctx(
        &e,
        lsf::clock,
        lsf::measure,
        Some(lsf::reread),
        lsf::confirm,
    );
    assert_eq!(
        step(&mut c, &lsf::CLOCK),
        CycleOutcome::Stayed,
        "nothing has room in cycle 1"
    );
    let cycle1 = log_of(&e).len();
    // Cycle 2 sees a stale 66%, below `--session-at`, and its re-read fails,
    // so it decides on the held 95% as high-use evidence (issue #3489).
    // `spare` is at 68%: 32 points of headroom, 27 more than the live login
    // has at 95%, and 2 more than it has at 70%.
    lsf::CLOCK.store(at1 + 2 * INTERVAL, std::sync::atomic::Ordering::SeqCst);
    set(&lsf::LIVE, &[Live::Passive(66.0, 41.0, 2 * INTERVAL)]);
    set(&lsf::OTHERS, &spare_at_68());
    lsf::STEP.store(0, std::sync::atomic::Ordering::SeqCst);
    let got = step(&mut c, &lsf::CLOCK);
    let log = log_of(&e);
    let cycle2 = &log[cycle1..];
    assert_eq!(lsf::live_calls(), 1, "{log}");
    // Issue #3489: the live read failed and the held 95% is evidence of high
    // use, so the login is not kept on its own figure: the cycle decides on 95%.
    assert!(
        !cycle2.contains(&fresh_msg::kept_live(&ProfileName::parse("work").unwrap())),
        "{log}"
    );
    // Issue #1906: no target has session room, so the cycle stays.
    assert_eq!(got, CycleOutcome::Stayed, "{log}");
    assert_eq!(swaps(cycle2), 0, "{log}");
    assert!(
        matches!(c.whys.last(), Some(Some(NoMove::NoSessionRoom { .. }))),
        "{:?}",
        c.whys
    );
    assert!(!cycle2.contains("ALERT: no profile has capacity"), "{log}");
    let (stale, failed) = (log.find(STALE), log.find(FAILED));
    assert!(
        stale.is_some() && failed.is_some() && stale < failed,
        "failure logged:\n{log}"
    );
}

lane!(lsg);

/// Issue #1906 changed this test's expectation. A failed probe after 90% is
/// still decided on 90%, not on the threshold, but `spare` at 75% is above
/// `--session-at` 70 minus `--margin` 5, so no move takes it, for any
/// reason (the maintainer's ruling of 11 December 01:37Z, rule 1). Before, the cycle
/// swapped to it with `reason=projected`. The cycle stays, for want of
/// session room, and makes no ALERT that says no login has capacity.
#[test]
fn e2c_a_failed_probe_after_90_percent_never_takes_a_target_without_session_room() {
    let e = env();
    take_key_from_home(&e);
    seed(&lsg::CLOCK);
    set(&lsg::LIVE, &[Live::Direct(90.0, 41.0)]);
    set(&lsg::OTHERS, &spare_full());
    let mut c = ctx(
        &e,
        lsg::clock,
        lsg::measure,
        Some(lsg::reread),
        lsg::confirm,
    );
    assert_ne!(step(&mut c, &lsg::CLOCK), CycleOutcome::Swapped);
    let cycle1 = log_of(&e).len();
    // `spare` at 75%: 15 more headroom than 90%, none more than 70%.
    set(&lsg::LIVE, &[Live::Failed]);
    set(
        &lsg::OTHERS,
        &[
            ("spare", rd(75.0, 40.0, None)),
            ("work", rd(0.0, 40.0, None)),
        ],
    );
    lsg::STEP.store(0, std::sync::atomic::Ordering::SeqCst);
    let got = step(&mut c, &lsg::CLOCK);
    let log = log_of(&e);
    let cycle2 = &log[cycle1..];
    assert_ne!(got, CycleOutcome::Swapped, "{log}");
    assert_eq!(swaps(&log), 0, "{log}");
    assert!(
        matches!(c.whys.last(), Some(Some(NoMove::NoSessionRoom { .. }))),
        "{:?}",
        c.whys
    );
    assert!(!cycle2.contains("ALERT: no profile has capacity"), "{log}");
}

// --- A live re-read preserves an explicit evidence timestamp ----------------

lane!(lst);

#[test]
fn e2d_a_live_reread_preserves_its_evidence_timestamp() {
    let e = env();
    seed(&lst::CLOCK);
    let t1 = lst::clock();
    set(
        &lst::LIVE,
        &[
            Live::Direct(40.0, 41.0),
            Live::Direct(50.0, 41.0),
            Live::Passive(50.0, 41.0, INTERVAL + 1),
        ],
    );
    set(&lst::OTHERS, &spare_room());
    // Stamped at t1 + 140, 100 s before cycle 3's clock: 40% to 58% over
    // 140 s projects 58 + 15.4 = 73.4. Dated by the clock (t1 + 240) it
    // would be 18 points over 240 s, 58 + 9 = 67, and a stay.
    set(&lst::REREAD, &[rd(58.0, 41.0, Some(t1 + 140))]);
    let mut c = ctx(
        &e,
        lst::clock,
        lst::measure,
        Some(lst::reread),
        lst::confirm,
    );
    assert_eq!(step(&mut c, &lst::CLOCK), CycleOutcome::Stayed);
    assert_eq!(
        step(&mut c, &lst::CLOCK),
        CycleOutcome::Stayed,
        "50 + 10 = 60"
    );
    let got = step(&mut c, &lst::CLOCK);
    let log = log_of(&e);
    assert_eq!(lst::live_calls(), 1, "{log}");
    assert_eq!(got, CycleOutcome::Swapped, "58 + 15.4 >= 70: {log}");
    assert_eq!(swaps(&log), 1, "{log}");
    assert!(log.contains("reason=projected"), "{log}");
}

// --- A live reading from the future is read again ---------------------------

lane!(lfu);

#[test]
fn e2e_a_live_reading_stamped_after_the_clock_is_read_again() {
    let e = env();
    seed(&lfu::CLOCK);
    set(&lfu::LIVE, &[Live::Passive(40.0, 20.0, -60)]);
    set(&lfu::OTHERS, &spare_room());
    set(&lfu::REREAD, &[rd(80.0, 20.0, None)]);
    let mut c = ctx(
        &e,
        lfu::clock,
        lfu::measure,
        Some(lfu::reread),
        lfu::confirm,
    );
    let got = step(&mut c, &lfu::CLOCK);
    let log = log_of(&e);
    assert_eq!(lfu::live_calls(), 1, "observed_at = t + 60: {log}");
    assert_eq!(stale_lines(&log), 1, "{log}");
    assert_eq!(got, CycleOutcome::Swapped, "decided on s=80%: {log}");
}

lane!(le3);

#[test]
fn e3_an_old_reading_with_no_reread_hook_and_far_from_the_threshold_stays() {
    let e = env();
    seed(&le3::CLOCK);
    set(&le3::LIVE, &[Live::Passive(40.0, 20.0, 3 * INTERVAL)]);
    set(&le3::OTHERS, &spare_room());
    let mut c = ctx(&e, le3::clock, le3::measure, None, le3::confirm);
    assert_eq!(step(&mut c, &le3::CLOCK), CycleOutcome::Stayed);
    let log = log_of(&e);
    assert_eq!(stale_lines(&log), 0, "no read was made: {log}");
    assert_eq!(swaps(&log), 0, "{log}");
}

// --- A login rising 10 points a cycle -----------------------------------------------

fn rising() -> Vec<Live> {
    [22.0, 32.0, 42.0, 50.0, 63.0]
        .into_iter()
        .map(|s| Live::Direct(s, 41.0))
        .collect()
}

lane!(lk);

#[test]
fn rising_replay_stays_until_63_then_swaps_with_reason_projected() {
    let e = env();
    seed(&lk::CLOCK);
    set(&lk::LIVE, &rising());
    set(&lk::OTHERS, &spare_room());
    let mut c = ctx(&e, lk::clock, lk::measure, Some(lk::reread), lk::confirm);
    for s in [22, 32, 42, 50] {
        let got = step(&mut c, &lk::CLOCK);
        assert_eq!(got, CycleOutcome::Stayed, "s={s}%: {}", log_of(&e));
    }
    let got = step(&mut c, &lk::CLOCK);
    let log = log_of(&e);
    assert_eq!(got, CycleOutcome::Swapped, "63 projects to 76: {log}");
    assert_eq!(swaps(&log), 1, "{log}");
    assert!(
        log.contains("swap work->spare live s=63% w=41%") && log.contains("reason=projected"),
        "{log}"
    );
    assert_eq!(lk::live_calls(), 0, "{log}");
}

lane!(lkn);

#[test]
fn rising_with_no_candidate_alerts_at_63_and_rereads_the_third_identical_reading() {
    let e = env();
    seed(&lkn::CLOCK);
    let mut script = rising();
    // Cycles 6 and 7: the status line rewrites 63%; only a cached figure
    // can be frozen.
    script.push(cached(63.0, 41.0)); // cycle 6: unchanged once
    script.push(cached(63.0, 41.0)); // cycle 7: unchanged twice
    set(&lkn::LIVE, &script);
    set(&lkn::OTHERS, &spare_full());
    set(&lkn::REREAD, &[rd(63.0, 41.0, None)]);
    let mut c = ctx(
        &e,
        lkn::clock,
        lkn::measure,
        Some(lkn::reread),
        lkn::confirm,
    );
    for _ in 0..4 {
        step(&mut c, &lkn::CLOCK);
    }
    assert!(
        !log_of(&e).contains("ALERT: no profile has capacity"),
        "no ALERT below the projection: {}",
        log_of(&e)
    );
    step(&mut c, &lkn::CLOCK);
    let log = log_of(&e);
    assert!(
        log.contains("ALERT: no profile has capacity live=work s=63% w=41%"),
        "cycle 5 alerts on the projection: {log}"
    );
    step(&mut c, &lkn::CLOCK);
    assert_eq!(lkn::live_calls(), 0, "cycle 6: one unchanged cycle");
    step(&mut c, &lkn::CLOCK);
    let log = log_of(&e);
    assert_eq!(lkn::live_calls(), 1, "cycle 7 is re-read: {log}");
    assert_eq!(stale_lines(&log), 1, "{log}");
    assert_eq!(swaps(&log), 0, "{log}");
    assert_eq!(ino_at(&e.live()), Some(e.l), "work's login stays live");
}

lane!(lpr);

/// The decision on the projected 76% runs under the overflow-aware rules
/// (`affinity::outlook`). Issue #3962: the rate is the larger of the whole
/// series' and the two newest points', 13 points in an interval. `spare` at
/// 72% has room 28 against the 24 the projection leaves `work`, short of the
/// 29 a move needs. Issue #2910
/// changed this expectation (ruling D10): the live login still has room and
/// a login is eligible, so the cycle is a stay with its note, not the
/// no-capacity ALERT; it is never a silent stay, and never a move.
#[test]
fn rising_with_only_plan_room_stays_with_a_note_at_63_and_never_moves_for_room() {
    let e = env();
    seed(&lpr::CLOCK);
    set(&lpr::LIVE, &rising());
    set(
        &lpr::OTHERS,
        &[
            ("spare", rd(72.0, 40.0, None)),
            ("work", rd(0.0, 40.0, None)),
        ],
    );
    let mut c = ctx(
        &e,
        lpr::clock,
        lpr::measure,
        Some(lpr::reread),
        lpr::confirm,
    );
    for _ in 0..4 {
        assert_eq!(step(&mut c, &lpr::CLOCK), CycleOutcome::Stayed);
    }
    step(&mut c, &lpr::CLOCK);
    let log = log_of(&e);
    assert_eq!(basis(&c), Some(Basis::Projected), "{log}");
    assert!(
        log.contains("stay: live room 24, best other login has room 28, a move needs 29"),
        "cycle 5 says why it stays on the projection: {log}"
    );
    assert_eq!(swaps(&log), 0, "no plan-room move on a projection: {log}");
    assert_eq!(ino_at(&e.live()), Some(e.l), "work's login stays live");
}

// --- A swap clears the series ----------------------------------------------

lane!(ls);

#[test]
fn a_failed_probe_just_after_a_projected_swap_is_damped_as_usual() {
    let e = env();
    seed(&ls::CLOCK);
    set(
        &ls::LIVE,
        &[
            Live::Direct(50.0, 41.0),
            Live::Direct(63.0, 41.0),
            Live::Failed,
        ],
    );
    set(&ls::OTHERS, &spare_room());
    let mut c = ctx(&e, ls::clock, ls::measure, Some(ls::reread), ls::confirm);
    step(&mut c, &ls::CLOCK);
    assert_eq!(step(&mut c, &ls::CLOCK), CycleOutcome::Swapped);
    // `spare` is live now; its first failed probe has no series behind it.
    let got = step(&mut c, &ls::CLOCK);
    let log = log_of(&e);
    assert_ne!(got, CycleOutcome::Swapped, "{log}");
    assert_eq!(swaps(&log), 1, "no flip back to work: {log}");
}

// --- Dry run --------------------------------------------------------------

lane!(ldr);

#[test]
fn a_dry_run_rereads_an_old_live_reading_and_writes_nothing() {
    let e = env();
    seed(&ldr::CLOCK);
    set(&ldr::LIVE, &[Live::Passive(40.0, 20.0, 3 * INTERVAL)]);
    set(&ldr::OTHERS, &spare_room());
    set(&ldr::REREAD, &[rd(80.0, 20.0, None)]);
    let before = std::fs::read(&e.rs.ledger).unwrap();
    let mut c = ctx(
        &e,
        ldr::clock,
        ldr::measure,
        Some(ldr::reread),
        ldr::confirm,
    );
    let got = run_cycle(&mut c, Mode::DryRun).unwrap();
    assert_eq!(
        ldr::calls(),
        ["work"],
        "the dry run re-reads the live login"
    );
    assert!(
        ldr::READ_ONLY.load(std::sync::atomic::Ordering::SeqCst),
        "the re-read ran on a read-only context"
    );
    assert_eq!(
        got,
        CycleOutcome::Swapped,
        "a real cycle would swap on s=80%"
    );
    assert_eq!(std::fs::read(&e.rs.ledger).unwrap(), before, "no write");
    assert_eq!(ino_at(&e.live()), Some(e.l), "work's login stays live");
}

// --- The live re-read goes through `Ctx::reread_live` only ------------------

lane!(lhk);

#[test]
fn the_live_reread_uses_the_live_hook_and_never_the_target_hook() {
    let e = env();
    seed(&lhk::CLOCK);
    set(&lhk::LIVE, &[cached(40.0, 20.0)]);
    set(&lhk::OTHERS, &spare_room());
    set(&lhk::REREAD, &[rd(40.0, 20.0, None)]);
    let mut c = ctx(&e, lhk::clock, lhk::measure, None, lhk::confirm);
    // The target hook reads profile directories with refresh allowed; the
    // live login must never be read through it.
    c.reread = Some(lhk::reread);
    for _ in 0..3 {
        assert_eq!(step(&mut c, &lhk::CLOCK), CycleOutcome::Stayed);
    }
    let log = log_of(&e);
    assert_eq!(
        lhk::live_calls(),
        0,
        "no live read by the target hook: {log}"
    );
    assert_eq!(stale_lines(&log), 0, "no live hook, no re-read: {log}");

    c.reread = None;
    c.reread_live = Some(lhk::reread);
    // With no live hook, cycle 3's re-read could not be made, and a re-read
    // that was not made proves nothing: the frozen count was kept, so the
    // fourth identical reading is still frozen and is read by the live hook.
    step(&mut c, &lhk::CLOCK);
    let log = log_of(&e);
    assert_eq!(lhk::live_calls(), 1, "frozen, read by the live hook: {log}");
    assert_eq!(stale_lines(&log), 1, "{log}");
    // That re-read agreed (40%): the count restarts.
    step(&mut c, &lhk::CLOCK);
    assert_eq!(lhk::live_calls(), 1, "one unchanged cycle after the reset");
}

// --- A cache that stays frozen below a re-read is read again every cycle ---

lane!(lfz);

#[test]
fn a_cache_frozen_below_a_disagreeing_reread_is_read_again_every_cycle() {
    let e = env();
    seed(&lfz::CLOCK);
    // The status-line cache stays at 63% while the login climbs.
    set(&lfz::LIVE, &[cached(63.0, 20.0)]);
    set(&lfz::OTHERS, &spare_room());
    set(
        &lfz::REREAD,
        &[
            rd(65.0, 20.0, None),
            // Issue #3962: a slow climb, so that the rate between the two
            // newest points does not project the swap a cycle early.
            rd(66.0, 20.0, None),
            rd(71.0, 20.0, None),
        ],
    );
    let mut c = ctx(
        &e,
        lfz::clock,
        lfz::measure,
        Some(lfz::reread),
        lfz::confirm,
    );
    assert_eq!(step(&mut c, &lfz::CLOCK), CycleOutcome::Stayed);
    assert_eq!(step(&mut c, &lfz::CLOCK), CycleOutcome::Stayed);
    assert_eq!(lfz::live_calls(), 0);
    // Cycle 3: frozen, re-read at 65%.
    assert_eq!(step(&mut c, &lfz::CLOCK), CycleOutcome::Stayed);
    assert_eq!(lfz::live_calls(), 1);
    // The re-read disagreed: the cache is behind, and the frozen count is
    // kept on the cached 63%, not restarted by the re-read figure.
    assert!(c.live_series.behind(), "cache marked behind after cycle 3");
    let unchanged3 = c.live_series.unchanged();
    assert!(
        unchanged3 >= FROZEN_CYCLES,
        "frozen count after cycle 3: {unchanged3}"
    );
    let len3 = c.live_series.len();
    // Cycle 4: the cache still says 63%. It is not a new session window and
    // not a fresh change: it is read again, at 66%.
    assert_eq!(step(&mut c, &lfz::CLOCK), CycleOutcome::Stayed);
    assert_eq!(lfz::live_calls(), 2, "{}", log_of(&e));
    assert!(c.live_series.behind(), "cache still behind after cycle 4");
    let unchanged4 = c.live_series.unchanged();
    assert_eq!(
        unchanged4,
        unchanged3 + 1,
        "the frozen count keeps rising while the cache stays at 63%"
    );
    assert!(
        c.live_series.len() >= len3,
        "the series was cleared as a new window: {} points after cycle 4, {len3} after cycle 3",
        c.live_series.len()
    );
    let r = c.live_series.rate(INTERVAL);
    assert!(
        r.is_some_and(|r| r > 0.0),
        "rate from the re-read figures: {r:?}"
    );
    // Cycle 5: read again at 71%, over --session-at.
    let got = step(&mut c, &lfz::CLOCK);
    let log = log_of(&e);
    assert_eq!(lfz::live_calls(), 3, "{log}");
    assert_eq!(stale_lines(&log), 3, "{log}");
    assert_eq!(got, CycleOutcome::Swapped, "decided on s=71%: {log}");
    assert!(log.contains("reason=threshold"), "{log}");
    assert_eq!(swaps(&log), 1, "{log}");
    // The swap hands the series to the new live login: the old login's
    // frozen count and behind mark do not follow it.
    assert_eq!(
        (
            c.live_series.unchanged(),
            c.live_series.behind(),
            c.live_series.len()
        ),
        (0, false, 0),
        "series reset by the swap (cycle 4 count was {unchanged4})"
    );
}

lane!(llg);

/// The cache is a passive reading observed at each cycle's own clock, as a
/// status line writes it, with no session reset time (crusty round 7: the
/// test used to model it as direct reads, which carry no observation time).
#[test]
fn a_moving_cache_still_below_a_disagreeing_reread_is_read_again() {
    let e = env();
    seed(&llg::CLOCK);
    set(
        &llg::LIVE,
        &[
            Live::Passive(63.0, 20.0, 0),
            Live::Passive(63.0, 20.0, 0),
            Live::Passive(63.0, 20.0, 0),
            Live::Passive(64.0, 20.0, 0),
            Live::Passive(69.0, 20.0, 0),
        ],
    );
    set(&llg::OTHERS, &spare_room());
    set(&llg::REREAD, &[rd(65.0, 20.0, None), rd(66.0, 20.0, None)]);
    let mut c = ctx(
        &e,
        llg::clock,
        llg::measure,
        Some(llg::reread),
        llg::confirm,
    );
    for _ in 0..3 {
        assert_eq!(step(&mut c, &llg::CLOCK), CycleOutcome::Stayed);
    }
    assert_eq!(llg::live_calls(), 1, "frozen on cycle 3");
    let len3 = c.live_series.len();
    // Cycle 4: the cache moved to 64%, newly stamped, still below the 65%
    // re-read. A newer time is not a new window: it is read again.
    assert_eq!(step(&mut c, &llg::CLOCK), CycleOutcome::Stayed);
    assert_eq!(llg::live_calls(), 2, "{}", log_of(&e));
    assert!(c.live_series.behind(), "still behind after cycle 4");
    assert!(c.live_series.len() > len3, "the series was not wiped");
    // Cycle 5: the cache is past the last re-read (66%), so it is current
    // again and is not read. The cycle is decided on the cached 69% with
    // the rate of 63, 65, 66, 69: 71% one interval ahead.
    let got = step(&mut c, &llg::CLOCK);
    let log = log_of(&e);
    assert_eq!(llg::live_calls(), 2, "{log}");
    assert_eq!(stale_lines(&log), 2, "{log}");
    assert_eq!(got, CycleOutcome::Swapped, "{log}");
    assert!(
        log.contains("swap work->spare live s=69% w=20%") && log.contains("reason=projected"),
        "decided on the cached 69%: {log}"
    );
}

lane!(lcr);

/// Crusty round 7's probe: the cache creeps up 63, 63, 63, 64, 65, 66, each
/// freshly stamped and in the same session window as the direct re-reads,
/// which read 66, 69 and 72. The creeping cache never clears the lag or the
/// series, so the cycle is decided on the re-reads.
#[test]
fn a_creeping_cache_in_the_same_window_never_clears_the_lag() {
    use std::sync::atomic::Ordering;
    let e = env();
    seed(&lcr::CLOCK);
    let resets = lcr::clock() + 3 * 3600;
    lcr::RESET.store(resets, Ordering::SeqCst);
    set(
        &lcr::LIVE,
        &[63.0, 63.0, 63.0, 64.0, 65.0, 66.0].map(|v| Live::Passive(v, 20.0, 0)),
    );
    set(&lcr::OTHERS, &spare_room());
    set(
        &lcr::REREAD,
        &[66.0, 69.0, 72.0].map(|v| in_window(rd(v, 20.0, None), resets)),
    );
    let mut c = ctx(
        &e,
        lcr::clock,
        lcr::measure,
        Some(lcr::reread),
        lcr::confirm,
    );
    assert_eq!(step(&mut c, &lcr::CLOCK), CycleOutcome::Stayed);
    assert_eq!(step(&mut c, &lcr::CLOCK), CycleOutcome::Stayed);
    // Cycle 3: frozen, re-read at 66%, and the cache is behind.
    assert_eq!(step(&mut c, &lcr::CLOCK), CycleOutcome::Stayed);
    assert_eq!(lcr::live_calls(), 1);
    assert!(c.live_series.behind());
    let len3 = c.live_series.len();
    assert_eq!(len3, 3, "63, 63, 66");
    // Cycle 4: the cache reads 64%, newer and lower in the same window. It
    // is stale: read again at 69%, the lag and the series kept. Over 63,
    // 63, 66, 69 the rate projects 71% one interval ahead.
    let got = step(&mut c, &lcr::CLOCK);
    let log = log_of(&e);
    assert_eq!(lcr::live_calls(), 2, "cycle 4 is read again: {log}");
    assert_eq!(stale_lines(&log), 2, "{log}");
    assert_eq!(
        got,
        CycleOutcome::Swapped,
        "decided on 69% and its rate: {log}"
    );
    assert!(log.contains("reason=projected"), "{log}");
}

// Issue comment: 100% -> 90%, then an older 0%/0% for the login just left.
//
// Issue #2857 moved the login swapped to from 90% to 65% session
// (`--session-at 70`). At 90% the swap was the plan-room swap onto a login
// past the threshold, which the rotator no longer makes, so there was no swap
// to bounce back from; at 65% it is a threshold swap onto a login with
// capacity, which is the swap the replay needs.
lane!(bounce);

#[test]
fn a_hundred_to_ninety_swap_never_bounces_back_on_older_zero_capacity() {
    use std::sync::atomic::Ordering;
    let e = env();
    seed(&bounce::CLOCK);
    let before_use = bounce::CLOCK.load(Ordering::SeqCst) - 1;
    set(&bounce::LIVE, &[Live::Direct(100.0, 20.0)]);
    set(&bounce::OTHERS, &[("spare", rd(65.0, 20.0, None))]);
    set(&bounce::REREAD, &[exh(100.0, 20.0)]);
    let mut c = ctx(
        &e,
        bounce::clock,
        bounce::measure,
        Some(bounce::reread),
        bounce::confirm,
    );
    assert_eq!(step(&mut c, &bounce::CLOCK), CycleOutcome::Swapped);
    assert_eq!(ino_at(&e.live()), Some(e.t), "65% spare becomes live");
    // Its next measured value is 100%. Work looks completely unused, but
    // that measurement predates its most recent use.
    set(&bounce::OTHERS, &[("work", rd(0.0, 0.0, Some(before_use)))]);
    c.reread = Some(bounce::reread);
    let got = step(&mut c, &bounce::CLOCK);
    let log = log_of(&e);
    assert_ne!(got, CycleOutcome::Swapped, "{log}");
    assert_eq!(swaps(&log), 1, "{log}");
    assert_eq!(
        ino_at(&e.live()),
        Some(e.t),
        "exhausted work is not restored"
    );
    assert_eq!(bounce::calls(), ["work"], "required target reread");
    assert!(
        log.contains("reading stale s=0% w=0%; fresh s=100% w=20%"),
        "{log}"
    );
}

// --- Crusty round 6: a live re-read after a slow measurement ----------------

lane!(lsl);

/// The measurement takes 5 s, so the live re-read is dated 5 s after
/// `measured_at`, where `spare`'s initial reading is dated. The direct
/// confirmation still runs once and does not consume the live re-read script.
#[test]
fn a_live_reread_after_a_slow_measurement_confirms_the_target_once() {
    use std::sync::atomic::Ordering;
    let e = env();
    seed(&lsl::CLOCK);
    lsl::MEASURE_SECS.store(5, Ordering::SeqCst);
    set(&lsl::LIVE, &[Live::Passive(40.0, 20.0, INTERVAL + 1)]);
    set(&lsl::OTHERS, &spare_room());
    // The live re-read reports 75%; target confirmation uses its own reading.
    set(&lsl::REREAD, &[rd(75.0, 20.0, None), Probed::failed()]);
    let mut c = ctx(
        &e,
        lsl::clock,
        lsl::measure,
        Some(lsl::reread),
        lsl::confirm,
    );
    let got = step(&mut c, &lsl::CLOCK);
    let log = log_of(&e);
    assert_eq!(lsl::calls(), ["work"]);
    assert_eq!(*lsl::TARGET_CALLS.lock().unwrap(), ["spare"]);
    assert_eq!(stale_lines(&log), 1, "{log}");
    assert!(!log.contains("ALERT: no profile has capacity"), "{log}");
    assert_eq!(got, CycleOutcome::Swapped, "decided on s=75%: {log}");
    assert!(log.contains("reason=threshold"), "{log}");
    assert_eq!(ino_at(&e.live()), Some(e.t), "spare's login is live");
}

// --- Crusty round 6: a frozen 66% near the threshold whose re-read fails ---
//
// The status line keeps rewriting an old 66% (`--session-at 70 --margin
// 5`). Whether or not its observation time moves, the third identical
// reading is read again; when that read fails, the cycle is decided on 70%:
// a swap or the ALERT, never a stay. The failure keeps the frozen count, so
// the next identical cycle reads again rather than trusting the 66%.
//
// A `no-capacity` ALERT while the live reading is below 100% is advisory
// (#1907, `capacity::Room::alert`): the cycle returns `Stayed` and the
// ledger keeps the key in `advisory_alert`. A decided stay clears that
// field, so it tells the ALERT from the stay these tests rule out.

/// The ledger's advisory ALERT key, set by a no-capacity ALERT and cleared
/// by a stay.
fn advisory(e: &Env) -> Option<String> {
    e.rs.load_ledger().unwrap().unwrap().advisory_alert
}

fn basis(c: &Ctx) -> Option<Basis> {
    c.live_outlook.as_ref().map(|o| o.basis)
}

lane!(lfm);

#[test]
fn a_frozen_66_with_a_moving_cache_time_whose_reread_fails_swaps() {
    let e = env();
    seed(&lfm::CLOCK);
    // Observed at each cycle's own clock: the time moves, the figures do not.
    set(&lfm::LIVE, &[Live::Passive(66.0, 41.0, 0)]);
    set(&lfm::OTHERS, &spare_room());
    let mut c = ctx(
        &e,
        lfm::clock,
        lfm::measure,
        Some(lfm::reread),
        lfm::confirm,
    );
    assert_eq!(step(&mut c, &lfm::CLOCK), CycleOutcome::Stayed);
    assert_eq!(step(&mut c, &lfm::CLOCK), CycleOutcome::Stayed);
    assert_eq!(lfm::live_calls(), 0);
    let got = step(&mut c, &lfm::CLOCK);
    let log = log_of(&e);
    assert_eq!(lfm::live_calls(), 1, "the third identical reading: {log}");
    let (stale, failed) = (log.find(STALE), log.find(FAILED));
    assert!(failed.is_some() && stale < failed, "failure logged:\n{log}");
    // Issue #3458: the live read failed, so the login is kept.
    assert_eq!(got, CycleOutcome::Stayed, "{log}");
    assert!(
        log.contains(&fresh_msg::kept_live(&ProfileName::parse("work").unwrap())),
        "{log}"
    );
}

lane!(lfa);

#[test]
fn a_frozen_66_with_a_moving_cache_time_whose_reread_fails_alerts_and_is_read_again() {
    let e = env();
    seed(&lfa::CLOCK);
    set(&lfa::LIVE, &[Live::Passive(66.0, 41.0, 0)]);
    set(&lfa::OTHERS, &spare_full());
    let mut c = ctx(
        &e,
        lfa::clock,
        lfa::measure,
        Some(lfa::reread),
        lfa::confirm,
    );
    assert_eq!(step(&mut c, &lfa::CLOCK), CycleOutcome::Stayed);
    assert_eq!(step(&mut c, &lfa::CLOCK), CycleOutcome::Stayed);
    assert_eq!(advisory(&e), None, "no ALERT on 66% as measured");
    let got = step(&mut c, &lfa::CLOCK);
    let log = log_of(&e);
    assert_eq!(lfa::live_calls(), 1, "{log}");
    // Issue #3458: a failed live re-read keeps the live login and decides
    // nothing on the unread side.
    assert_eq!(basis(&c), None, "no decision on an unread live side: {log}");
    assert!(
        log.contains(&fresh_msg::kept_live(&ProfileName::parse("work").unwrap())),
        "{log}"
    );
    assert_eq!(got, CycleOutcome::Stayed, "{log}");
    assert!(
        c.live_series.unchanged() >= FROZEN_CYCLES,
        "the failed re-read kept the frozen count: {}",
        c.live_series.unchanged()
    );
    // Cycle 4: the same 66% is still frozen and is read again, not trusted.
    step(&mut c, &lfa::CLOCK);
    let log = log_of(&e);
    assert_eq!(lfa::live_calls(), 2, "read again on cycle 4: {log}");
    assert_eq!(stale_lines(&log), 2, "{log}");
    assert_eq!(basis(&c), None, "{log}");
    assert_eq!(swaps(&log), 0, "{log}");
}

lane!(lff);

#[test]
fn a_frozen_66_with_a_fixed_cache_time_whose_reread_fails_alerts_and_is_read_again() {
    let e = env();
    seed(&lff::CLOCK);
    // Observed once, at cycle 1's clock: the reading only ages.
    set(
        &lff::LIVE,
        &[
            Live::Passive(66.0, 41.0, 0),
            Live::Passive(66.0, 41.0, INTERVAL),
            Live::Passive(66.0, 41.0, 2 * INTERVAL),
            Live::Passive(66.0, 41.0, 3 * INTERVAL),
        ],
    );
    set(&lff::OTHERS, &spare_full());
    let mut c = ctx(
        &e,
        lff::clock,
        lff::measure,
        Some(lff::reread),
        lff::confirm,
    );
    assert_eq!(step(&mut c, &lff::CLOCK), CycleOutcome::Stayed);
    assert_eq!(step(&mut c, &lff::CLOCK), CycleOutcome::Stayed);
    assert_eq!(lff::live_calls(), 0);
    step(&mut c, &lff::CLOCK);
    let log = log_of(&e);
    assert_eq!(lff::live_calls(), 1, "{log}");
    assert_eq!(basis(&c), None, "{log}");
    assert!(
        log.contains(&fresh_msg::kept_live(&ProfileName::parse("work").unwrap())),
        "{log}"
    );
    step(&mut c, &lff::CLOCK);
    let log = log_of(&e);
    assert_eq!(lff::live_calls(), 2, "{log}");
    assert_eq!(basis(&c), None, "{log}");
    assert_eq!(swaps(&log), 0, "{log}");
}

// --- Crusty round 8: organisation affinity (#2136) on the outlook ----------
//
// `work` (org A) is live; `spare` (org A) and `third` (org B) are stored
// (`tests_issue_2136::fixture`). The outlook is decided with the cycle's one
// affinity need, worked out on the reading as measured, so a projected or
// substituted figure never makes a confirmed crossing, nor makes one
// sooner. A crossing waits for the reading as measured: a measured
// threshold, or the failed-probe swap after three failures.

/// Runs `test` on the two-organisation fixture, with the process
/// environment `tests_issue_2136` runs its cycles under.
#[cfg(target_os = "linux")]
fn in_two_orgs(test: impl FnOnce(&Env)) {
    use serde_json::json;
    let e = super::tests_issue_2136::fixture(json!("org-a"), json!("org-a"), json!("org-b"));
    let _lock = crate::test_support::env_lock()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let _env = crate::test_support::EnvGuard::set([
        ("HOME", e.home.to_str().unwrap()),
        ("AMPLIHACK_CLAUDE_PROFILE_ROOT", e.root.to_str().unwrap()),
    ]);
    test(&e);
}

/// The inode of `name`'s stored login, to tell which login went live.
#[cfg(target_os = "linux")]
fn stored(e: &Env, name: &str) -> Option<u64> {
    use super::super::tests_swap::CREDS;
    ino_at(&e.root.join(name).join(CREDS))
}

lane!(lo1);

/// Crusty's case: `work` at 63% projected to 76%, `spare` (org A) at 40%
/// and `third` (org B) at 0%. The projected swap goes to `spare`, never
/// across to `third`, which has more headroom.
#[cfg(target_os = "linux")]
#[test]
fn o1_a_projected_swap_takes_the_same_organisation_login_over_more_headroom() {
    in_two_orgs(|e| {
        let wanted = stored(e, "spare");
        seed(&lo1::CLOCK);
        set(
            &lo1::LIVE,
            &[Live::Direct(50.0, 41.0), Live::Direct(63.0, 41.0)],
        );
        set(
            &lo1::OTHERS,
            &[
                ("spare", rd(40.0, 40.0, None)),
                ("third", rd(0.0, 0.0, None)),
            ],
        );
        let mut c = ctx(e, lo1::clock, lo1::measure, Some(lo1::reread), lo1::confirm);
        assert_eq!(step(&mut c, &lo1::CLOCK), CycleOutcome::Stayed);
        let got = step(&mut c, &lo1::CLOCK);
        let log = log_of(e);
        assert_eq!(got, CycleOutcome::Swapped, "{log}");
        assert_eq!(ino_at(&e.live()), wanted, "spare's login is live: {log}");
        assert!(log.contains(" swap work->spare "), "{log}");
        assert!(log.contains("reason=projected"), "{log}");
        assert!(!log.contains("work->third"), "{log}");
        assert!(!log.contains("affinity: crossing"), "{log}");
    });
}

lane!(lo5);

/// Issue #2910 (D3): the hold on a move off a login that still has room onto
/// one at or above `--session-at` does not apply to a projected swap. `work`
/// at 63% is projected to 76%, which leaves it 24 points; `spare` (org A) at
/// 70/10 has 30, the margin more, and is at `--session-at` (70). Issue #1906
/// changed this test's expectation: a projected swap never takes a login at
/// or above `--session-at`, so the cycle stays, with the session-room note
/// rather than the hold note.
#[cfg(target_os = "linux")]
#[test]
fn o5_a_projected_swap_onto_a_login_past_session_at_is_not_taken() {
    in_two_orgs(|e| {
        let wanted = stored(e, "spare");
        seed(&lo5::CLOCK);
        let mut l = e.rs.load_ledger().unwrap().unwrap();
        l.swapped_at = Some(lo5::clock() - 60);
        e.rs.save_ledger(&l).unwrap();
        set(
            &lo5::LIVE,
            &[Live::Direct(50.0, 41.0), Live::Direct(63.0, 41.0)],
        );
        set(
            &lo5::OTHERS,
            &[
                ("spare", rd(70.0, 10.0, None)),
                ("third", exh(100.0, 100.0)),
            ],
        );
        let mut c = ctx(e, lo5::clock, lo5::measure, Some(lo5::reread), lo5::confirm);
        assert_eq!(step(&mut c, &lo5::CLOCK), CycleOutcome::Stayed);
        let got = step(&mut c, &lo5::CLOCK);
        let log = log_of(e);
        assert_eq!(basis(&c), Some(Basis::Projected), "{log}");
        assert_eq!(got, CycleOutcome::Stayed, "{log}");
        assert_ne!(ino_at(&e.live()), wanted, "work stays live: {log}");
        assert!(!log.contains(" swap work->spare "), "{log}");
        assert!(!log.contains("held after last swap"), "{log}");
        assert!(
            matches!(c.whys.last(), Some(Some(NoMove::NoSessionRoom { .. }))),
            "{:?}",
            c.whys
        );
    });
}

lane!(lo2);

/// Only `third` (org B) has capacity. The projection to 76% does not
/// cross, and is not the no-capacity ALERT either: there is capacity, in
/// another organisation. Issue #2910 changed the third cycle (ruling S1):
/// the measured 76% still leaves `work` room, and a login with room never
/// crosses, so it stays with a note. At 100% it has none, and that threshold
/// swap crosses, with the crossing warning.
#[cfg(target_os = "linux")]
#[test]
fn o2_a_projection_never_crosses_and_a_login_with_no_room_does() {
    in_two_orgs(|e| {
        let third = stored(e, "third");
        seed(&lo2::CLOCK);
        set(
            &lo2::LIVE,
            &[
                Live::Direct(50.0, 41.0),
                Live::Direct(63.0, 41.0),
                Live::Direct(76.0, 41.0),
                Live::Direct(100.0, 41.0),
            ],
        );
        set(
            &lo2::OTHERS,
            &[("spare", exh(100.0, 100.0)), ("third", rd(0.0, 0.0, None))],
        );
        let mut c = ctx(e, lo2::clock, lo2::measure, Some(lo2::reread), lo2::confirm);
        assert_eq!(step(&mut c, &lo2::CLOCK), CycleOutcome::Stayed);
        let got = step(&mut c, &lo2::CLOCK);
        let log = log_of(e);
        assert_eq!(basis(&c), Some(Basis::Projected), "{log}");
        assert_eq!(
            got,
            CycleOutcome::Stayed,
            "no crossing on a forecast: {log}"
        );
        assert_eq!(swaps(&log), 0, "{log}");
        assert!(!log.contains("ALERT"), "capacity exists, across: {log}");
        let got = step(&mut c, &lo2::CLOCK);
        let log = log_of(e);
        assert_eq!(
            got,
            CycleOutcome::Stayed,
            "a login with room never crosses: {log}"
        );
        assert_eq!(swaps(&log), 0, "{log}");
        assert!(log.contains("stay: live room 24"), "{log}");
        assert!(!log.contains("ALERT"), "{log}");
        let got = step(&mut c, &lo2::CLOCK);
        let log = log_of(e);
        assert_eq!(got, CycleOutcome::Swapped, "{log}");
        assert_eq!(ino_at(&e.live()), third, "{log}");
        assert!(
            log.contains("swap work->third live s=100% w=41% target s=0% w=0% reason=threshold"),
            "{log}"
        );
        assert!(log.contains("affinity: crossing work->third"), "{log}");
        assert!(!log.contains("reason=projected"), "{log}");
    });
}

lane!(lo3);

/// A failed probe after 66%: the substituted 70% leaves `work` 30 points.
/// `spare` (org A, 32 points) would not beat 70% by `--margin`; `third`
/// (org B, 100 points) would, but another login's headroom never makes a
/// failed-probe swap sooner: damping applies. Issue #1906 changed the
/// target: `spare` at 68% is above `--session-at` 70 minus `--margin` 5, so
/// the failed-probe move never takes it (the maintainer's ruling of 11
/// December 01:37Z, rule 1). The failed-probe swap on failure 3 goes to `third`, the
/// only login with session room, and crosses, as a failed-probe move may.
#[cfg(target_os = "linux")]
#[test]
fn o3_a_failed_probe_swap_skips_a_same_org_target_without_session_room() {
    in_two_orgs(|e| {
        take_key_from_home(e);
        let wanted = stored(e, "third");
        seed(&lo3::CLOCK);
        set(&lo3::LIVE, &[Live::Direct(66.0, 41.0), Live::Failed]);
        set(
            &lo3::OTHERS,
            &[
                ("spare", rd(68.0, 40.0, None)),
                ("third", rd(0.0, 0.0, None)),
            ],
        );
        let mut c = ctx(e, lo3::clock, lo3::measure, Some(lo3::reread), lo3::confirm);
        assert_eq!(step(&mut c, &lo3::CLOCK), CycleOutcome::Stayed);
        for nth in 1..=2 {
            let got = step(&mut c, &lo3::CLOCK);
            let log = log_of(e);
            assert_eq!(basis(&c), Some(Basis::Substituted), "failure {nth}");
            assert_eq!(got, CycleOutcome::StayedUnread, "failure {nth}: {log}");
            assert!(
                log.contains(&format!("stay: live probe failed ({nth}/3)")),
                "failure {nth}: {log}"
            );
        }
        let got = step(&mut c, &lo3::CLOCK);
        let log = log_of(e);
        assert_eq!(got, CycleOutcome::Swapped, "{log}");
        assert_eq!(ino_at(&e.live()), wanted, "{log}");
        assert!(
            log.contains("swap work->third live failed target s=0% w=0% reason=failed-probe"),
            "{log}"
        );
        assert!(!log.contains("swap work->spare"), "{log}");
        assert_eq!(swaps(&log), 1, "{log}");
    });
}

lane!(lo4);

/// A failed probe after 66% with only `third` (org B) to go to: the
/// failed-probe rules may cross, since a dead login needs relief, but the
/// substitution never makes that crossing sooner, though `third` beats
/// 70% easily. The crossing is the failed-probe swap on failure 3. Issue
/// #2910 keeps this (review of PR #3048): a live login whose probe has
/// failed three times in a row cannot be shown to run work, so it may cross
/// as one with no room does.
#[cfg(target_os = "linux")]
#[test]
fn o4_a_substitution_never_makes_a_crossing_sooner() {
    in_two_orgs(|e| {
        take_key_from_home(e);
        let third = stored(e, "third");
        seed(&lo4::CLOCK);
        set(&lo4::LIVE, &[Live::Direct(66.0, 41.0), Live::Failed]);
        set(
            &lo4::OTHERS,
            &[("spare", exh(100.0, 100.0)), ("third", rd(0.0, 0.0, None))],
        );
        let mut c = ctx(e, lo4::clock, lo4::measure, Some(lo4::reread), lo4::confirm);
        assert_eq!(step(&mut c, &lo4::CLOCK), CycleOutcome::Stayed);
        for nth in 1..=2 {
            let got = step(&mut c, &lo4::CLOCK);
            let log = log_of(e);
            assert_eq!(basis(&c), Some(Basis::Substituted), "failure {nth}");
            assert_eq!(got, CycleOutcome::StayedUnread, "failure {nth}: {log}");
            assert_eq!(swaps(&log), 0, "failure {nth}: {log}");
            assert!(
                log.contains(&format!("stay: live probe failed ({nth}/3)")),
                "failure {nth}: {log}"
            );
            assert!(!log.contains("ALERT"), "failure {nth}: {log}");
        }
        let got = step(&mut c, &lo4::CLOCK);
        let log = log_of(e);
        assert_eq!(got, CycleOutcome::Swapped, "{log}");
        assert_eq!(ino_at(&e.live()), third, "{log}");
        assert!(
            log.contains("swap work->third live failed target s=0% w=0% reason=failed-probe"),
            "{log}"
        );
        assert!(log.contains("affinity: crossing work->third"), "{log}");
        assert!(!log.contains("reason=projected"), "{log}");
    });
}
