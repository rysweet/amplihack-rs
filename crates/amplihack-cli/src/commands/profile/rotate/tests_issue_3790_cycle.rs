//! Issue #3790: a login whose sign-in end time has passed is judged by its
//! usage probe when the margin is disabled. Issue #3808 makes enabled
//! margins include elapsed ends, without authorizing dead-login recovery.
//!
//! `work` is live in `~/.claude` and `spare` is parked, in a private home
//! and profile root (`tests_swap::env`). A stand-in `claude auth status`
//! (`StandIn`) reports the end times, a stand-in clock moves past them, and
//! a stand-in usage reader (`Ctx.measure`) hands the test's readings to the
//! real decision. The ledger, the rotate log and the end-time cache are the
//! real ones under the fixture root. Every test runs the real `run_cycle`.
//! No real login or tool is read. Lines are matched on their start
//! (`sign_in_end::PASSED`), never on their full wording.

use super::cycle::{Ctx, Mode, run_cycle};
use super::decide::{Decision, Probed};
use super::identify::Skip;
use super::log::Sink;
use super::observe::{Measurement, Snap, decide_measured, snapshot};
use super::tests_fixture_identity;
use super::tests_issue_1870::rd;
use super::tests_revalidate_cause::{ctx_with, log_of, probes_for};
use super::tests_swap::{Env, env, n};
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::State;
use crate::commands::profile::sign_in_end::{cache_path, utc};
use crate::commands::profile::tests_sign_in_end::StandIn;
use std::cell::Cell;

const HOUR: i64 = 3600;
const DAY: i64 = 86_400;

thread_local! {
    static NOW: Cell<i64> = const { Cell::new(0) };
    /// The live login's session and week use, as the stand-in reads.
    static LIVE: Cell<(f64, f64)> = const { Cell::new((10.0, 10.0)) };
    /// `spare`'s session and week use; `None` is a failed probe.
    static SPARE: Cell<Option<(f64, f64)>> = const { Cell::new(Some((10.0, 10.0))) };
}

fn now() -> i64 {
    NOW.with(Cell::get)
}

fn measure(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    let (session, week) = LIVE.with(Cell::get);
    let spare = SPARE
        .with(Cell::get)
        .map_or_else(Probed::failed, |(s, w)| rd(s, w, None));
    let probes = probes_for(snap, &[("spare", spare)]);
    decide_measured(ctx, snap, rd(session, week, None), probes, (ctx.now)())
}

/// The end time `secs` from the stand-in clock's now, as `claude` prints it.
fn at(secs: i64) -> String {
    utc(Some(now() + secs))
}

/// The fixture, a stand-in that reports `work` (live) ending in 30 days,
/// and a context that reads it, with the default 2-hour margin.
fn setup() -> (Env, StandIn, Ctx) {
    NOW.with(|c| c.set(chrono::Utc::now().timestamp()));
    LIVE.with(|c| c.set((10.0, 10.0)));
    SPARE.with(|c| c.set(Some((10.0, 10.0))));
    let (e, s) = (env(), StandIn::new());
    s.answer("live", &at(30 * DAY));
    let mut ctx = ctx_with(&e, measure);
    ctx.pause = |_| {};
    ctx.now = now;
    ctx.identity = tests_fixture_identity::read;
    ctx.sign_in_claude = s.claude();
    // No upgrade: below the thresholds only a threshold makes a swap due.
    ctx.settings.upgrade_margin = 100;
    assert_eq!(ctx.settings.sign_in_end_margin, 2 * HOUR as u64);
    (e, s, ctx)
}

/// A snapshot as a cycle has it once it measures.
fn snap_of(e: &Env, ctx: &Ctx) -> Snap {
    let mut snap = snapshot(ctx, &State::new(&e.root).unwrap()).unwrap();
    let mut out = Sink::new(None, false, false);
    super::sign_in_end::read_unlocked(ctx, &mut out, &mut snap);
    snap
}

fn cycle(ctx: &mut Ctx) {
    ctx.identity_budget.reset();
    run_cycle(ctx, Mode::Watch).unwrap();
}

fn live_of(e: &Env) -> Option<String> {
    e.rs.load_ledger().unwrap().unwrap().live
}

/// The passed-end lines the rotate log holds for `name`.
fn passed_lines(e: &Env, name: &str) -> usize {
    let start = format!("{} profile {name} ", super::sign_in_end::PASSED);
    log_of(e).lines().filter(|l| l.contains(&start)).count()
}

/// The margin ALERTs the rotate log holds for `name`.
fn margin_alerts(e: &Env, name: &str) -> usize {
    let start = format!("ALERT: profile {name} sign-in ends ");
    let log = log_of(e);
    let alerts = log.lines().filter(|l| l.contains(&start));
    alerts.filter(|l| l.contains("margin")).count()
}

/// `spare`'s end time as the end-time cache file holds it.
fn cached_cause(e: &Env) -> Option<String> {
    let raw = std::fs::read(cache_path(&e.root)).unwrap();
    let file: serde_json::Value = serde_json::from_slice(&raw).unwrap();
    file["entries"]["spare"]["cause"]
        .as_str()
        .map(str::to_string)
}

fn cached_end(e: &Env) -> Option<i64> {
    let raw = std::fs::read(cache_path(&e.root)).unwrap();
    let file: serde_json::Value = serde_json::from_slice(&raw).unwrap();
    file["entries"]["spare"]["end"].as_i64()
}

#[test]
fn a_passed_end_with_margin_disabled_is_a_target_and_logged_once() {
    let (e, s, mut ctx) = setup();
    ctx.settings.sign_in_end_margin = 0;
    let end = now() - 3 * HOUR;
    s.answer("spare", &utc(Some(end)));
    SPARE.with(|c| c.set(Some((1.0, 72.0))));
    let snap = snap_of(&e, &ctx);
    assert!(snap.candidates.contains(&n("spare")), "{:?}", snap.skips);
    assert!(!snap.skips.contains(&(n("spare"), Skip::SignInEnd)));
    // The live login has room: nothing moves, and the line is written once
    // over two cycles with the same end time.
    cycle(&mut ctx);
    cycle(&mut ctx);
    assert_eq!(live_of(&e).as_deref(), Some("work"));
    assert_eq!(passed_lines(&e, "spare"), 1, "{}", log_of(&e));
    let rec = e.rs.load_ledger().unwrap().unwrap().sign_in_end_alerts["spare"];
    assert_eq!((rec.end, rec.passed), (end, true));
    // At its session threshold the live login moves to `spare`.
    LIVE.with(|c| c.set((90.0, 10.0)));
    cycle(&mut ctx);
    assert_eq!(live_of(&e).as_deref(), Some("spare"), "{}", log_of(&e));
    assert_eq!(passed_lines(&e, "spare"), 1, "{}", log_of(&e));
}

#[test]
fn a_passed_end_with_margin_disabled_is_a_target_on_the_first_cycle() {
    let (e, s, mut ctx) = setup();
    ctx.settings.sign_in_end_margin = 0;
    s.answer("spare", &at(-3 * HOUR));
    SPARE.with(|c| c.set(Some((1.0, 72.0))));
    LIVE.with(|c| c.set((90.0, 10.0)));
    cycle(&mut ctx);
    assert_eq!(live_of(&e).as_deref(), Some("spare"), "{}", log_of(&e));
    assert_eq!(passed_lines(&e, "spare"), 1, "{}", log_of(&e));
}

#[test]
fn a_passed_end_whose_probe_fails_is_no_target_and_keeps_its_alert() {
    let (e, s, mut ctx) = setup();
    s.answer("spare", &at(-3 * HOUR));
    SPARE.with(|c| c.set(None));
    LIVE.with(|c| c.set((90.0, 10.0)));
    cycle(&mut ctx);
    cycle(&mut ctx);
    assert_eq!(live_of(&e).as_deref(), Some("work"), "{}", log_of(&e));
    assert_eq!(margin_alerts(&e, "spare"), 1, "{}", log_of(&e));
    assert_eq!(passed_lines(&e, "spare"), 0, "{}", log_of(&e));
    let rec = e.rs.load_ledger().unwrap().unwrap().sign_in_end_alerts["spare"];
    assert!(rec.margin && !rec.passed);
}

#[test]
fn an_end_ahead_within_the_margin_is_still_no_target() {
    let (e, s, mut ctx) = setup();
    s.answer("spare", &at(30 * 60));
    let snap = snap_of(&e, &ctx);
    assert!(snap.skips.contains(&(n("spare"), Skip::SignInEnd)));
    assert!(!snap.candidates.contains(&n("spare")));
    LIVE.with(|c| c.set((90.0, 10.0)));
    cycle(&mut ctx);
    assert_eq!(live_of(&e).as_deref(), Some("work"), "{}", log_of(&e));
    assert_eq!(passed_lines(&e, "spare"), 0);
}

#[test]
fn a_live_login_past_its_end_that_answers_still_makes_a_swap_due() {
    let (e, s, mut ctx) = setup();
    let end = now() - HOUR;
    s.answer("live", &utc(Some(end)));
    s.answer("spare", &at(20 * DAY));
    // Below every threshold, with room: only an end time could make it due.
    LIVE.with(|c| c.set((40.0, 10.0)));
    let snap = snap_of(&e, &ctx);
    assert_eq!(snap.sign_in_ends.get("work"), Some(&end));
    assert!(matches!(measure(&ctx, &snap).unwrap().decision,
        Decision::Swap { to, reason: super::decide::Reason::SignInEnd } if to == n("spare")));
    cycle(&mut ctx);
    cycle(&mut ctx);
    assert_eq!(live_of(&e).as_deref(), Some("spare"), "{}", log_of(&e));
    assert_eq!(passed_lines(&e, "work"), 1, "{}", log_of(&e));
}

#[test]
fn a_cached_end_that_passes_is_read_again_once_and_a_later_end_is_used() {
    let (e, s, mut ctx) = setup();
    let first = now() + DAY;
    s.answer("spare", &utc(Some(first)));
    cycle(&mut ctx);
    assert_eq!((s.count("spare"), cached_end(&e)), (1, Some(first)));
    // The end passes; `claude` now reports a later one.
    NOW.with(|c| c.set(first + HOUR));
    let later = now() + 3 * DAY;
    s.answer("spare", &utc(Some(later)));
    cycle(&mut ctx);
    assert_eq!(s.count("spare"), 2, "one more run for the passed end");
    assert_eq!(cached_end(&e), Some(later));
    let rec = e.rs.load_ledger().unwrap().unwrap().sign_in_end_alerts["spare"];
    assert_eq!(rec.end, later, "the cycle used the later end");
    assert_eq!(passed_lines(&e, "spare"), 0, "{}", log_of(&e));
    cycle(&mut ctx);
    assert_eq!(s.count("spare"), 2, "no run for an end ahead");
    assert_eq!(s.count("live"), 1, "the live end is still ahead");
}

#[test]
fn a_passed_end_read_again_is_not_read_a_third_time() {
    let (e, s, mut ctx) = setup();
    let end = now() + DAY;
    s.answer("spare", &utc(Some(end)));
    cycle(&mut ctx);
    // The end passes and `claude` reports the same end, then fails.
    NOW.with(|c| c.set(end + HOUR));
    cycle(&mut ctx);
    assert_eq!(s.count("spare"), 2);
    s.fail("spare");
    cycle(&mut ctx);
    cycle(&mut ctx);
    assert_eq!(s.count("spare"), 2, "once for each passed end");
    assert_eq!(cached_end(&e), Some(end));
}

#[test]
fn a_failed_read_of_a_passed_end_keeps_the_end_it_had() {
    let (e, s, mut ctx) = setup();
    let end = now() + DAY;
    s.answer("spare", &utc(Some(end)));
    cycle(&mut ctx);
    NOW.with(|c| c.set(end + HOUR));
    s.fail("spare");
    SPARE.with(|c| c.set(None));
    cycle(&mut ctx);
    assert_eq!(s.count("spare"), 2);
    assert_eq!(cached_end(&e), Some(end), "the end is not lost");
    assert!(
        cached_cause(&e).is_some(),
        "the failed read keeps its cause beside the end"
    );
    assert_eq!(margin_alerts(&e, "spare"), 1, "{}", log_of(&e));
    cycle(&mut ctx);
    assert_eq!(s.count("spare"), 2, "no retry");
}

#[test]
fn a_dry_run_reads_no_passed_end_again() {
    let (e, s, mut ctx) = setup();
    let end = now() + DAY;
    s.answer("spare", &utc(Some(end)));
    cycle(&mut ctx);
    NOW.with(|c| c.set(end + HOUR));
    ctx.read_only = true;
    let snap = snap_of(&e, &ctx);
    assert_eq!(snap.sign_in_ends.get("spare"), Some(&end));
    assert_eq!(s.count("spare"), 1, "a dry run starts no claude");
    let cached = super::sign_in_end::cached(&ctx, &snap.sign_in_logins);
    assert_eq!(cached.get("spare"), Some(&end));
    assert_eq!(s.count("spare"), 1, "a cache-only read starts no claude");
}
