//! Issue #3702: a live login whose usage reading answers HTTP 429 near the
//! session line, in real cycles.
//!
//! The swap, journal, ledger and log are the real ones, under a temporary
//! private HOME and profile root (`tests_swap::env()`: `work` live, `spare`
//! stored), with the #2211 stand-in usage source (`lane!`). The live probe's
//! failure carries the `HTTP 429` label, as the measurement gives it. The
//! target's confirming read is the lane's own stand-in. The figures are
//! synthetic and the logins invented. Settings are `--session-at 95
//! --margin 3`, as on the host of 7 and 11 December.
//!
//! The tests check decisions, targets and fields, never wording, and use no
//! timer, retry or poll: the clock is the lane's synthetic one.

use super::super::cycle::{Ctx, CycleOutcome, Mode, run_cycle};
use super::super::decide::Probed;
use super::super::decide::target_seen::Extra;
use super::super::decide::target_seen::tests_issue_2910_fixture::{clock, fleet, name, unread};
use super::super::fresh::live::Held;
use super::super::measure::ProbeLabel;
use super::super::observe::{self, Measurement, Snap};
use super::super::tests_issue_1870::rd;
use super::super::tests_revalidate_cause::{ctx_with, log_of};
use super::super::tests_swap::{Env, env, ino_at};
use super::tests_issue_2211_cycle::Live;
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::State;
use crate::commands::profile::auto_switch::kit::now;
use crate::commands::profile::name::ProfileName;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::time::Duration;

const INTERVAL: i64 = 120;

/// A reading as the stand-in lanes expect it; no reset time is supplied.
fn in_window(p: Probed, _resets: i64) -> Probed {
    p
}

/// The measurement a lane gives, with a failed live probe labelled
/// `HTTP 429`, as the rotator's own measurement labels a 429: the label is
/// in the cycle's `Extra` when the decision is made (issue #3879), so the
/// lane's measurement is decided again with it.
fn with_429(
    c: &Ctx,
    s: &Snap,
    m: Result<Measurement, ProfileError>,
) -> Result<Measurement, ProfileError> {
    let m = m?;
    let Some((probe, probes)) = m.probed.clone() else {
        return Ok(m);
    };
    if probe.reading != Probed::failed().reading {
        return Ok(m);
    }
    let mut extra = m.seen.extra.clone();
    extra.live_label = Some(ProbeLabel::Http429);
    observe::decide_with(c, s, probe, probes, m.measured_at, &extra)
}

/// Removes the API key the test home holds. The key would fail the probe of
/// every login once live, so the home-key rule turns a swap made only
/// because the live probe failed into a stay (`damp::keep_for_home_key`).
fn take_key_from_home(e: &Env) {
    use super::super::tests_swap::{json, private};
    let path = e.home.join(".claude.json");
    let mut home = json(&path);
    home.as_object_mut().unwrap().remove("primaryApiKey");
    private(&path, &home.to_string());
}

fn ctx(
    e: &Env,
    clock: fn() -> i64,
    measure: super::super::cycle::MeasureFn,
    confirm: super::super::fresh::RereadFn,
) -> Ctx {
    let mut c = ctx_with(e, measure);
    c.reread = Some(confirm);
    c.reread_live = None;
    c.now = clock;
    c.settings.interval = INTERVAL as u64;
    c.settings.session_at = 95;
    c.settings.margin = 3;
    c
}

/// Runs one watch cycle with the live login reading `live`, then moves the
/// lane's clock on by one interval.
fn step(
    c: &mut Ctx,
    clock: &AtomicI64,
    script: &std::sync::Mutex<Vec<Live>>,
    live: Live,
) -> CycleOutcome {
    *script.lock().unwrap() = vec![live];
    let got = run_cycle(c, Mode::Watch).unwrap();
    clock.fetch_add(INTERVAL, Ordering::SeqCst);
    got
}

lane!(near);
lane!(below);
lane!(dec11);

fn near_measure(c: &Ctx, s: &Snap) -> Result<Measurement, ProfileError> {
    with_429(c, s, near::measure(c, s))
}

fn below_measure(c: &Ctx, s: &Snap) -> Result<Measurement, ProfileError> {
    with_429(c, s, below::measure(c, s))
}

fn dec11_measure(c: &Ctx, s: &Snap) -> Result<Measurement, ProfileError> {
    with_429(c, s, dec11::measure(c, s))
}

/// `spare` at 70% of its session: 25 points more headroom than `work` at
/// 94%, below the default `--upgrade-margin` 30, so no upgrade moves a live
/// login that reads; and 27 more than the substituted 95% leaves, above
/// `--margin` 3.
fn spare_at(session: f64) -> Vec<(&'static str, Probed)> {
    vec![("spare", rd(session, 20.0, None))]
}

/// (a) The live login's last reading, 94%, is within `--margin` of
/// `--session-at`, and its next reading answers 429. The swap is due at
/// once, with no failed-probe damping. Issue #3734: after the 429 the cycle
/// makes no further usage read, so the target gate does not read `spare`,
/// no target is confirmed and the cycle raises the ALERT on `work`.
#[test]
fn a_live_login_unknown_near_the_line_alerts_at_once_with_no_read_after_the_429() {
    let e = env();
    take_key_from_home(&e);
    near::CLOCK.store(now(), Ordering::SeqCst);
    *near::OTHERS.lock().unwrap() = spare_at(70.0);
    let mut c = ctx(&e, near::clock, near_measure, near::confirm);
    let first = step(&mut c, &near::CLOCK, &near::LIVE, Live::Direct(94.0, 51.0));
    assert_eq!(first, CycleOutcome::Stayed, "{}", log_of(&e));
    near::TARGET_CALLS.lock().unwrap().clear();
    // The first 429: failed-probe damping alone would wait for three.
    let got = step(&mut c, &near::CLOCK, &near::LIVE, Live::Failed);
    let log = log_of(&e);
    assert_eq!(got, CycleOutcome::Alerted, "{log}");
    assert_eq!(ino_at(&e.live()), Some(e.l), "work stays live: {log}");
    // Issue #3734: the live read answered HTTP 429, so the cycle reads no
    // target again.
    let confirmed = near::TARGET_CALLS.lock().unwrap().clone();
    assert!(confirmed.is_empty(), "{confirmed:?}");
}

/// (b) The same, with a last reading well below the line: no swap is due
/// on the unknown reading, so the first failure stays, as failed-probe
/// damping has it.
#[test]
fn a_live_login_unknown_well_below_the_line_stays() {
    let e = env();
    take_key_from_home(&e);
    below::CLOCK.store(now(), Ordering::SeqCst);
    *below::OTHERS.lock().unwrap() = spare_at(70.0);
    let mut c = ctx(&e, below::clock, below_measure, below::confirm);
    let first = step(
        &mut c,
        &below::CLOCK,
        &below::LIVE,
        Live::Direct(50.0, 51.0),
    );
    assert_eq!(first, CycleOutcome::Stayed, "{}", log_of(&e));
    let got = step(&mut c, &below::CLOCK, &below::LIVE, Live::Failed);
    let log = log_of(&e);
    assert_ne!(got, CycleOutcome::Swapped, "{log}");
    assert_eq!(ino_at(&e.live()), Some(e.l), "work stays live: {log}");
}

/// The 11 December sequence. The live login read 94%, then answered 429
/// three times. The one other plan login is at 94% of its session, which
/// #3752's rule 1 never takes under `--session-at 95 --margin 3`, so no
/// swap, failed-probe moves included. Later, that login cannot be read
/// either (429): with no candidate known to have room, the cycles stay.
#[test]
fn the_11_december_sequence_never_lands_on_a_login_at_94_percent() {
    let e = env();
    take_key_from_home(&e);
    dec11::CLOCK.store(now(), Ordering::SeqCst);
    *dec11::OTHERS.lock().unwrap() = spare_at(94.0);
    let mut c = ctx(&e, dec11::clock, dec11_measure, dec11::confirm);
    let first = step(
        &mut c,
        &dec11::CLOCK,
        &dec11::LIVE,
        Live::Direct(94.0, 51.0),
    );
    assert_eq!(first, CycleOutcome::Stayed, "{}", log_of(&e));
    for k in 1..=3 {
        let got = step(&mut c, &dec11::CLOCK, &dec11::LIVE, Live::Failed);
        let log = log_of(&e);
        assert_ne!(got, CycleOutcome::Swapped, "429 number {k}: {log}");
        // Issue #3879: a 429 is not a failed live probe, so it is not counted.
        assert_eq!(c.failed_live, 0, "{log}");
        assert_eq!(ino_at(&e.live()), Some(e.l), "work stays live: {log}");
    }
    *dec11::OTHERS.lock().unwrap() = vec![("spare", unread())];
    for k in 4..=5 {
        let got = step(&mut c, &dec11::CLOCK, &dec11::LIVE, Live::Failed);
        let log = log_of(&e);
        assert_ne!(got, CycleOutcome::Swapped, "429 number {k}: {log}");
        assert_eq!(ino_at(&e.live()), Some(e.l), "work stays live: {log}");
    }
}

lane!(held);

/// Whether the `held` lane's failed live probe answers 429 this cycle.
static HELD_429: AtomicBool = AtomicBool::new(false);

fn held_measure(c: &Ctx, s: &Snap) -> Result<Measurement, ProfileError> {
    if HELD_429.load(Ordering::SeqCst) {
        with_429(c, s, held::measure(c, s))
    } else {
        held::measure(c, s)
    }
}

/// Issue #3879, review round 1: a 429 read holds the count; it does not
/// reset it. Two failed live probes that are not 429s, then a 429, then one
/// more that is not: the last makes the failed-probe swap. Had the 429 reset
/// the count, the last probe would be the first and the host would stay.
#[test]
fn a_live_429_read_between_failed_probes_holds_the_count() {
    let e = env();
    take_key_from_home(&e);
    held::CLOCK.store(now(), Ordering::SeqCst);
    *held::OTHERS.lock().unwrap() = spare_at(70.0);
    let mut c = ctx(&e, held::clock, held_measure, held::confirm);
    let first = step(&mut c, &held::CLOCK, &held::LIVE, Live::Direct(50.0, 51.0));
    assert_eq!(first, CycleOutcome::Stayed, "{}", log_of(&e));
    for (k, is_429, count) in [(1, false, 1), (2, false, 2), (3, true, 2)] {
        HELD_429.store(is_429, Ordering::SeqCst);
        let got = step(&mut c, &held::CLOCK, &held::LIVE, Live::Failed);
        let log = log_of(&e);
        assert_ne!(got, CycleOutcome::Swapped, "failure {k}: {log}");
        assert_eq!(c.failed_live, count, "failure {k}: {log}");
        assert_eq!(ino_at(&e.live()), Some(e.l), "work stays live: {log}");
    }
    HELD_429.store(false, Ordering::SeqCst);
    let got = step(&mut c, &held::CLOCK, &held::LIVE, Live::Failed);
    let log = log_of(&e);
    assert_eq!(got, CycleOutcome::Swapped, "{log}");
    assert_eq!(ino_at(&e.live()), Some(e.t), "spare is live: {log}");
    assert!(log.contains("reason=failed-probe"), "{log}");
}

/// The live login's last accepted reading stays on the cycle line, with
/// its age, while its session window is open, however long ago it was read;
/// once its window has closed it is no longer shown.
#[test]
fn the_live_logins_last_reading_shows_with_its_age_while_its_window_is_open() {
    let f = fleet(&["example"], &[]);
    let fresh = clock();
    let mut ctx = super::super::tests_revalidate_cause::ctx_with(
        &f.e,
        super::super::decide::target_seen::tests_issue_2910_fixture::stub,
    );
    let state = State::new(ctx.store.root()).unwrap();
    let snap = observe::snapshot(&ctx, &state).unwrap();
    let work = name("work");
    let age = 1800;
    let resets = fresh + 600;
    ctx.live_series.hold(
        &work,
        Held {
            at: fresh - age,
            session: 94.0,
            week: 51.0,
            resets: Some(resets),
            week_resets: None,
        },
    );
    let other = name("example");
    let mut extra = Extra::for_cycle(
        ctx.store.root(),
        vec![(other.clone(), ProbeLabel::Http429)],
        Vec::new(),
        &[],
        snap.measured_live(),
        fresh,
    );
    extra.live_label = Some(ProbeLabel::Http429);
    let m = observe::decide_with(
        &ctx,
        &snap,
        unread(),
        vec![(other, unread())],
        fresh,
        &extra,
    )
    .unwrap();
    let (live, _) = super::super::log::cycle_shown(&ctx, &snap, &m, fresh);
    assert_eq!(live.label, Some(ProbeLabel::Http429.as_str()));
    assert_eq!(live.cached, Some(age as u64));
    assert_eq!(live.session, Some(94.0));
    assert_eq!(live.week, Some(51.0));
    let (live, _) = super::super::log::cycle_shown(&ctx, &snap, &m, resets);
    assert_eq!(live.label, Some(ProbeLabel::Http429.as_str()));
    assert_eq!(live.cached, None, "the window has closed");
    assert_eq!(live.session, None);
}

lane!(stored);
lane!(statusline);

/// The live re-read as production gives it after a 429: a failed reading
/// labelled `HTTP 429`, counted by the lane.
fn stored_429(c: &Ctx, who: &ProfileName, left: Duration) -> (Probed, Option<ProbeLabel>) {
    (stored::reread(c, who, left).0, Some(ProbeLabel::Http429))
}

fn statusline_429(c: &Ctx, who: &ProfileName, left: Duration) -> (Probed, Option<ProbeLabel>) {
    (
        statusline::reread(c, who, left).0,
        Some(ProbeLabel::Http429),
    )
}

/// Writes `work`'s stored reading, `session` percent, read `age` seconds
/// before `t`, from `source` (`direct` or `statusline`).
fn store_work(e: &Env, t: i64, session: f64, age: i64, source: &str) {
    store_work_at(e, t - age, session, t + 3600, source);
}

/// Writes `work`'s stored reading, `session` percent, observed at
/// `observed`, in a session window that resets at `resets`.
fn store_work_at(e: &Env, observed: i64, session: f64, resets: i64, source: &str) {
    super::super::tests_swap::private(
        &e.root.join(".auto-switch.d/usage.json"),
        &serde_json::json!({"version":1,"accounts":{"work":{
            "five_hour":{"used_percentage":session,"resets_at":resets},
            "seven_day":{"used_percentage":51,"resets_at":observed+86400},
            "observed_at":observed,"source":source
        }}})
        .to_string(),
    );
}

/// Issue #3702, point 3. The live login's measured reading is ten minutes
/// old, so the cycle reads it again. The rotator's own direct reading, read
/// 10 seconds ago, is newer than the measured one, so the re-read takes it
/// and sends no request: the stand-in that would answer 429 is never called.
/// That reading, 97%, is over the line, so the cycle swaps to `spare`.
#[test]
fn the_live_re_read_takes_a_newer_stored_direct_reading_and_sends_nothing() {
    let e = env();
    take_key_from_home(&e);
    let t = now();
    stored::CLOCK.store(t, Ordering::SeqCst);
    store_work(&e, t, 97.0, 10, "direct");
    *stored::OTHERS.lock().unwrap() = spare_at(70.0);
    let mut c = ctx(&e, stored::clock, stored::measure, stored::confirm);
    c.reread_live = Some(stored_429);
    let got = step(
        &mut c,
        &stored::CLOCK,
        &stored::LIVE,
        Live::Passive(50.0, 51.0, 600),
    );
    let log = log_of(&e);
    assert_eq!(stored::live_calls(), 0, "no live request: {log}");
    assert_eq!(got, CycleOutcome::Swapped, "{log}");
    assert_eq!(ino_at(&e.live()), Some(e.t), "spare is live: {log}");
}

/// The same with a stored status-line reading: it is not one the rotator
/// read from the usage endpoint, so the re-read sends its request. The
/// request answers 429, and the live login is kept for the cycle.
#[test]
fn the_live_re_read_still_reads_when_the_stored_reading_is_not_direct() {
    let e = env();
    take_key_from_home(&e);
    let t = now();
    statusline::CLOCK.store(t, Ordering::SeqCst);
    store_work(&e, t, 97.0, 10, "statusline");
    *statusline::OTHERS.lock().unwrap() = spare_at(70.0);
    let mut c = ctx(
        &e,
        statusline::clock,
        statusline::measure,
        statusline::confirm,
    );
    c.reread_live = Some(statusline_429);
    let got = step(
        &mut c,
        &statusline::CLOCK,
        &statusline::LIVE,
        Live::Passive(50.0, 51.0, 600),
    );
    let log = log_of(&e);
    assert_eq!(statusline::live_calls(), 1, "{log}");
    assert_ne!(got, CycleOutcome::Swapped, "{log}");
    assert_eq!(ino_at(&e.live()), Some(e.l), "work stays live: {log}");
}

lane!(restart);

fn restart_measure(c: &Ctx, s: &Snap) -> Result<Measurement, ProfileError> {
    with_429(c, s, restart::measure(c, s))
}

/// A rotator restarted while its live login answers 429. The first rotator
/// read 94%, and the usage history kept that reading. The restarted one
/// starts with an empty series, half an hour later (well past the 300 s a
/// stored figure shows for), and its first live read answers 429. The
/// history's point stands in as the last known point, so the swap is due at
/// once. Issue #3734: after the 429 the cycle makes no further usage read,
/// so the target gate does not read `spare`, no target is confirmed and the
/// cycle raises the ALERT on `work`.
#[test]
fn after_a_restart_the_stored_reading_makes_the_swap_due_and_the_429_alerts() {
    let e = env();
    take_key_from_home(&e);
    restart::CLOCK.store(now(), Ordering::SeqCst);
    *restart::OTHERS.lock().unwrap() = spare_at(70.0);
    let mut before = ctx(&e, restart::clock, restart_measure, restart::confirm);
    let first = step(
        &mut before,
        &restart::CLOCK,
        &restart::LIVE,
        Live::Direct(94.0, 51.0),
    );
    assert_eq!(first, CycleOutcome::Stayed, "{}", log_of(&e));
    drop(before);
    restart::CLOCK.fetch_add(1800, Ordering::SeqCst);
    let mut c = ctx(&e, restart::clock, restart_measure, restart::confirm);
    let work = name("work");
    let t = restart::clock();
    assert!(c.live_series.last_known(&work, t).is_none());
    assert!(c.live_series.held(&work, t).is_none());
    restart::TARGET_CALLS.lock().unwrap().clear();
    let got = step(&mut c, &restart::CLOCK, &restart::LIVE, Live::Failed);
    let log = log_of(&e);
    assert_eq!(got, CycleOutcome::Alerted, "{log}");
    assert_eq!(ino_at(&e.live()), Some(e.l), "work stays live: {log}");
    // Issue #3734: the live read answered HTTP 429, so the cycle reads no
    // target again.
    let confirmed = restart::TARGET_CALLS.lock().unwrap().clone();
    assert!(confirmed.is_empty(), "{confirmed:?}");
}

lane!(reset);

fn reset_measure(c: &Ctx, s: &Snap) -> Result<Measurement, ProfileError> {
    with_429(c, s, reset::measure(c, s))
}

/// Crusty, PR #3761: the restart above, but `work`'s stored reading in
/// `usage.json` shows the session window that 94% was read in, so the
/// history's point carries that window's reset. Ten minutes after the
/// reading, the session reset; half an hour after it, the restarted
/// rotator's live read answers 429. The point is no floor once its session
/// has reset, so no swap is due: the failed read is the failed-probe
/// rules' alone, and damping keeps `work` live.
#[test]
fn after_a_restart_a_history_point_whose_session_has_reset_makes_no_swap_due() {
    let e = env();
    take_key_from_home(&e);
    let t0 = now();
    reset::CLOCK.store(t0, Ordering::SeqCst);
    *reset::OTHERS.lock().unwrap() = spare_at(70.0);
    let mut before = ctx(&e, reset::clock, reset_measure, reset::confirm);
    let first = step(
        &mut before,
        &reset::CLOCK,
        &reset::LIVE,
        Live::Direct(94.0, 51.0),
    );
    assert_eq!(first, CycleOutcome::Stayed, "{}", log_of(&e));
    drop(before);
    reset::CLOCK.fetch_add(1800, Ordering::SeqCst);
    let mut c = ctx(&e, reset::clock, reset_measure, reset::confirm);
    let work = name("work");
    let t = reset::clock();
    let restored = |c: &Ctx| super::super::fresh::live::restored(c, &work, t);
    // The window is still open: the point stands, with its known reset.
    store_work_at(&e, t0, 94.0, t0 + 3600, "direct");
    let (point, _) = restored(&c).expect("an open window is a floor");
    assert_eq!(point.resets, Some(t0 + 3600));
    // A later window opened after the point: the point's window had ended.
    store_work_at(&e, t0 + 1700, 3.0, t0 + 1700 + 18_000, "statusline");
    assert!(restored(&c).is_none(), "a later window opened at t0+1700");
    // The point's own window reset ten minutes after it.
    store_work_at(&e, t0, 94.0, t0 + 600, "direct");
    assert!(restored(&c).is_none(), "its session reset at t0+600");
    reset::TARGET_CALLS.lock().unwrap().clear();
    let got = step(&mut c, &reset::CLOCK, &reset::LIVE, Live::Failed);
    let log = log_of(&e);
    assert_ne!(got, CycleOutcome::Swapped, "{log}");
    assert_eq!(ino_at(&e.live()), Some(e.l), "work stays live: {log}");
}

/// After a restart nothing is held in memory. The live login's last reading
/// in the usage history, 94% read half an hour ago, shows on the cycle line
/// with its age while its session window can be open, and not after.
#[test]
fn after_a_restart_the_live_logins_stored_reading_shows_with_its_age() {
    let f = fleet(&["example"], &[]);
    let fresh = clock();
    let age = 1800;
    f.history("work", age, 94, 51);
    let ctx = super::super::tests_revalidate_cause::ctx_with(
        &f.e,
        super::super::decide::target_seen::tests_issue_2910_fixture::stub,
    );
    let state = State::new(ctx.store.root()).unwrap();
    let snap = observe::snapshot(&ctx, &state).unwrap();
    let work = name("work");
    assert!(ctx.live_series.held(&work, fresh).is_none());
    let other = name("example");
    let mut extra = Extra::for_cycle(
        ctx.store.root(),
        vec![(other.clone(), ProbeLabel::Http429)],
        Vec::new(),
        &[],
        snap.measured_live(),
        fresh,
    );
    extra.live_label = Some(ProbeLabel::Http429);
    let m = observe::decide_with(
        &ctx,
        &snap,
        unread(),
        vec![(other, unread())],
        fresh,
        &extra,
    )
    .unwrap();
    let (live, _) = super::super::log::cycle_shown(&ctx, &snap, &m, fresh);
    assert_eq!(live.label, Some(ProbeLabel::Http429.as_str()));
    assert_eq!(live.cached, Some(age as u64));
    assert_eq!(live.session, Some(94.0));
    assert_eq!(live.week, Some(51.0));
    let closed = fresh - age + super::super::fresh::live::SESSION_WINDOW_SECS;
    let (live, _) = super::super::log::cycle_shown(&ctx, &snap, &m, closed);
    assert_eq!(live.label, Some(ProbeLabel::Http429.as_str()));
    assert_eq!(live.cached, None, "the window has closed");
    assert_eq!(live.session, None);
}
