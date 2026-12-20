//! Issue #3750: the rotator and each login's sign-in end time. `work` is
//! live in `~/.claude` and `spare` is parked, in a temporary home and
//! profile root; a stand-in `claude auth status` reports the end times and
//! a stand-in clock moves them closer. Nothing reads a real login or tool.

use super::cycle::{Ctx, Mode, run_cycle};
use super::decide::{Decision, Reason};
use super::identify::Account;
use super::identify::Skip;
use super::log::Sink;
use super::observe::{Measurement, Snap, decide_measured, snapshot};
use super::pin::{self, PinState};
use super::settings::{self, Settings};
use super::tests::tests_fixture_identity;
use super::tests_issue_1870::rd;
use super::tests_revalidate_cause::{ctx_with, log_of, probes_for};
use super::tests_swap::{Env, env, login, n};
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::Liveness;
use crate::commands::profile::auto_switch::kit::State;
use crate::commands::profile::sign_in_end::{Claude, cache_path, utc};
use crate::commands::profile::tests_sign_in_end::{SENTINEL, StandIn};
use std::cell::Cell;
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs;
use std::path::Path;

const HOUR: i64 = 3600;
const DAY: i64 = 86_400;

thread_local! {
    static NOW: Cell<i64> = const { Cell::new(0) };
    /// The live login's session and week use, as the stand-in probe reads.
    static LIVE: Cell<(f64, f64)> = const { Cell::new((10.0, 10.0)) };
    /// `spare`'s session and week use, as the stand-in probe reads.
    static SPARE: Cell<(f64, f64)> = const { Cell::new((10.0, 10.0)) };
    static IDENTITY_READS: Cell<usize> = const { Cell::new(0) };
}

fn counted_identity(dir: &Path) -> Result<Account, &'static str> {
    IDENTITY_READS.with(|c| c.set(c.get() + 1));
    tests_fixture_identity::read(dir)
}

fn counted_cycle(ctx: &mut Ctx) -> usize {
    IDENTITY_READS.with(|c| c.set(0));
    cycle(ctx);
    IDENTITY_READS.with(Cell::get)
}

fn now() -> i64 {
    NOW.with(Cell::get)
}

/// `spare` reads `SPARE`, 10% of both windows unless a test sets it.
fn measure(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    let (session, week) = LIVE.with(Cell::get);
    let (spare_session, spare_week) = SPARE.with(Cell::get);
    let probes = probes_for(snap, &[("spare", rd(spare_session, spare_week, None))]);
    decide_measured(ctx, snap, rd(session, week, None), probes, (ctx.now)())
}

/// The end time `secs` from the stand-in clock's now, as `claude` prints it.
fn at(secs: i64) -> String {
    utc(Some(now() + secs))
}

fn ctx_for(e: &Env, claude: Claude) -> Ctx {
    let mut ctx = ctx_with(e, measure);
    ctx.pause = |_| {};
    ctx.now = now;
    ctx.identity = tests_fixture_identity::read;
    ctx.sign_in_claude = claude;
    // No upgrade: below the thresholds only an end time makes a swap due.
    ctx.settings.upgrade_margin = 100;
    ctx
}

/// The fixture, a stand-in that reports `work` (live) ending in 30 days,
/// and a context that reads it.
fn setup() -> (Env, StandIn, Ctx) {
    NOW.with(|c| c.set(chrono::Utc::now().timestamp()));
    LIVE.with(|c| c.set((10.0, 10.0)));
    SPARE.with(|c| c.set((10.0, 10.0)));
    let (e, s) = (env(), StandIn::new());
    s.answer("live", &at(30 * DAY));
    let ctx = ctx_for(&e, s.claude());
    (e, s, ctx)
}

/// A snapshot as a cycle has it once it measures: taken from the cache
/// (under the lock in a cycle), then read with the lock released.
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

fn sign_in_alerts(e: &Env, name: &str) -> Vec<String> {
    let start = format!("ALERT: profile {name} sign-in ends ");
    log_of(e)
        .lines()
        .filter_map(|l| l.find(&start).map(|i| l[i..].to_string()))
        .collect()
}

#[test]
fn a_target_within_the_margin_is_left_out_and_the_cycle_line_says_so() {
    let (e, s, mut ctx) = setup();
    let end = at(HOUR);
    s.answer("spare", &end);
    let snap = snap_of(&e, &ctx);
    assert!(!snap.candidates.contains(&n("spare")));
    assert!(snap.skips.contains(&(n("spare"), Skip::SignInEnd)));
    // The live login is at its session threshold; the one other login is
    // left out, so nothing moves.
    LIVE.with(|c| c.set((90.0, 10.0)));
    cycle(&mut ctx);
    assert_eq!(live_of(&e).as_deref(), Some("work"));
    let log = log_of(&e);
    assert!(
        log.lines()
            .filter(|l| l.contains("cycle live="))
            .any(|l| l.contains("spare") && l.contains(&end)),
        "the cycle line gives the end time: {log}"
    );
    // With the margin off, the same login is chosen.
    ctx.settings.sign_in_end_margin = 0;
    assert!(snap_of(&e, &ctx).candidates.contains(&n("spare")));
    cycle(&mut ctx);
    assert_eq!(live_of(&e).as_deref(), Some("spare"));
}

#[test]
fn a_live_login_within_the_margin_makes_a_swap_due() {
    let (e, s, mut ctx) = setup();
    s.answer("live", &at(HOUR));
    s.answer("spare", &at(20 * DAY));
    // Below every threshold, with room: only the end time makes it due.
    LIVE.with(|c| c.set((40.0, 10.0)));
    let snap = snap_of(&e, &ctx);
    let m = measure(&ctx, &snap).unwrap();
    let due = Decision::Swap {
        to: n("spare"),
        reason: Reason::SignInEnd,
    };
    assert_eq!(m.decision, due);
    assert!(Reason::SignInEnd.live_needs_it());
    ctx.settings.sign_in_end_margin = 0;
    assert_eq!(measure(&ctx, &snap).unwrap().decision, Decision::Stay);
    ctx.settings.sign_in_end_margin = 2 * HOUR as u64;
    cycle(&mut ctx);
    assert_eq!(live_of(&e).as_deref(), Some("spare"));
}

#[test]
fn a_live_login_within_the_margin_moves_to_a_target_with_less_room() {
    let (e, s, mut ctx) = setup();
    s.answer("live", &at(HOUR));
    s.answer("spare", &at(20 * DAY));
    // The live login has 60 room and `spare` 50: the room the live login
    // has ends with its sign-in, so any target with room will do.
    LIVE.with(|c| c.set((40.0, 10.0)));
    SPARE.with(|c| c.set((50.0, 10.0)));
    let snap = snap_of(&e, &ctx);
    let due = Decision::Swap {
        to: n("spare"),
        reason: Reason::SignInEnd,
    };
    assert_eq!(measure(&ctx, &snap).unwrap().decision, due);
    // Outside the margin the same readings move nothing.
    ctx.settings.sign_in_end_margin = 0;
    assert_eq!(measure(&ctx, &snap).unwrap().decision, Decision::Stay);
    ctx.settings.sign_in_end_margin = 2 * HOUR as u64;
    cycle(&mut ctx);
    assert_eq!(live_of(&e).as_deref(), Some("spare"));
}

/// The fixture with `live` within the margin, `spare` at the session use
/// `spare_session` gives for the settings, a hold of four hours and the last
/// swap a minute ago.
fn held(spare_session: fn(&Settings) -> f64) -> (Env, StandIn, Ctx) {
    let (e, s, mut ctx) = setup();
    s.answer("live", &at(HOUR));
    s.answer("spare", &at(20 * DAY));
    ctx.settings.hold = 4 * HOUR as u64;
    let session = spare_session(&ctx.settings);
    SPARE.with(|c| c.set((session, 10.0)));
    let mut l = e.rs.load_ledger().unwrap().unwrap();
    l.swapped_at = Some(now() - 60);
    e.rs.save_ledger(&l).unwrap();
    (e, s, ctx)
}

/// `--session-at` minus `--margin`, the most session a target may have.
fn room_line(s: &Settings) -> f64 {
    f64::from(s.session_at.saturating_sub(s.margin))
}

#[test]
fn a_recent_swap_does_not_hold_a_live_login_within_the_margin() {
    // `spare` is exactly at --session-at minus --margin, so it has session
    // room (rule 1 of #1906), and the last swap was a minute ago. The hold
    // outlasts the sign-in, so it does not apply: the move is made.
    let (e, _s, mut ctx) = held(room_line);
    let snap = snap_of(&e, &ctx);
    let due = Decision::Swap {
        to: n("spare"),
        reason: Reason::SignInEnd,
    };
    assert_eq!(measure(&ctx, &snap).unwrap().decision, due);
    cycle(&mut ctx);
    assert_eq!(live_of(&e).as_deref(), Some("spare"));
}

#[test]
fn a_live_login_within_the_margin_moves_only_to_a_target_with_session_room() {
    // `spare` is above --session-at minus --margin and below --session-at:
    // rule 1 of #1906 holds it back from every move onto a plan login, this
    // one included, so the rotator stays and the margin ALERT reports it.
    let (e, _s, mut ctx) = held(|s| room_line(s) + 1.0);
    let over = room_line(&ctx.settings) + 1.0;
    assert!(
        over < f64::from(ctx.settings.session_at),
        "between the lines"
    );
    let snap = snap_of(&e, &ctx);
    assert_eq!(measure(&ctx, &snap).unwrap().decision, Decision::Stay);
    cycle(&mut ctx);
    assert_eq!(live_of(&e).as_deref(), Some("work"));
    let l = e.rs.load_ledger().unwrap().unwrap();
    assert_eq!(l.alert, None, "no capacity ALERT: no hook is blocked");
    assert!(!sign_in_alerts(&e, "work").is_empty(), "the margin ALERT");
    // Past --session-at it is no target either.
    SPARE.with(|c| c.set((f64::from(ctx.settings.session_at) + 1.0, 10.0)));
    let snap = snap_of(&e, &ctx);
    assert_eq!(measure(&ctx, &snap).unwrap().decision, Decision::Stay);
}

#[test]
fn a_live_login_within_the_margin_with_no_target_stays_without_a_capacity_alert() {
    let (e, s, mut ctx) = setup();
    s.answer("live", &at(HOUR));
    s.answer("spare", &at(HOUR));
    cycle(&mut ctx);
    assert_eq!(live_of(&e).as_deref(), Some("work"));
    let l = e.rs.load_ledger().unwrap().unwrap();
    assert_eq!(
        l.alert, None,
        "the margin ALERT reports it; no hook is blocked"
    );
    assert_eq!(sign_in_alerts(&e, "work").len(), 2);
}

#[test]
fn each_alert_is_written_once_for_each_login_and_end_time() {
    let (e, s, mut ctx) = setup();
    let end = now() + 2 * DAY;
    s.answer("spare", &utc(Some(end)));
    cycle(&mut ctx);
    cycle(&mut ctx);
    let alerts = sign_in_alerts(&e, "spare");
    assert_eq!(alerts.len(), 1, "{alerts:?}");
    assert!(alerts[0].contains(&utc(Some(end))), "{alerts:?}");
    let l = e.rs.load_ledger().unwrap().unwrap();
    let rec = l.sign_in_end_alerts.get("spare").copied().unwrap();
    assert_eq!((rec.end, rec.days, rec.margin), (end, true, false));
    assert!(sign_in_alerts(&e, "work").is_empty(), "30 days away");
    // A restarted rotator reads the ledger and writes nothing again.
    let mut restarted = ctx_for(&e, s.claude());
    cycle(&mut restarted);
    assert_eq!(sign_in_alerts(&e, "spare").len(), 1);
    // Within the margin: one more, once.
    NOW.with(|c| c.set(end - HOUR));
    cycle(&mut restarted);
    cycle(&mut restarted);
    let alerts = sign_in_alerts(&e, "spare");
    assert_eq!(alerts.len(), 2, "{alerts:?}");
    let rec = e.rs.load_ledger().unwrap().unwrap().sign_in_end_alerts["spare"];
    assert_eq!((rec.end, rec.days, rec.margin), (end, true, true));
    // A new sign-in has a new end time, and its own ALERTs.
    s.answer("spare", &at(DAY));
    login(&e.slot("spare"));
    cycle(&mut restarted);
    cycle(&mut restarted);
    assert_eq!(sign_in_alerts(&e, "spare").len(), 3);
    let l = e.rs.load_ledger().unwrap().unwrap();
    assert_eq!(l.sign_in_end_alerts["spare"].end, now() + DAY);
    assert_eq!(s.count("spare"), 2, "one run for each login file");
}

/// A session runs on `spare`, so on a host where no link can be made it
/// is no target.
fn spare_in_use(_: &std::path::Path) -> Liveness {
    Liveness::Known(BTreeSet::from(["spare".to_string()]))
}

#[test]
fn a_login_that_is_no_target_still_gets_its_alerts() {
    let (e, s, mut ctx) = setup();
    ctx.scan = spare_in_use;
    // Issue #3988: only where no link can be made is it then no target.
    ctx.exchange = crate::commands::profile::auto_switch::kit::FakeExchange::absent();
    let end = now() + 2 * DAY;
    s.answer("spare", &utc(Some(end)));
    let snap = snap_of(&e, &ctx);
    assert!(snap.skips.contains(&(n("spare"), Skip::NoLink)));
    assert_eq!(snap.sign_in_ends.get("spare"), Some(&end));
    cycle(&mut ctx);
    cycle(&mut ctx);
    assert_eq!(sign_in_alerts(&e, "spare").len(), 1, "{}", log_of(&e));
    let rec = e.rs.load_ledger().unwrap().unwrap().sign_in_end_alerts["spare"];
    assert_eq!((rec.end, rec.days, rec.margin), (end, true, false));
    // Within the margin it is still no target, and is not left out as one.
    NOW.with(|c| c.set(end - HOUR));
    let snap = snap_of(&e, &ctx);
    assert!(!snap.skips.contains(&(n("spare"), Skip::SignInEnd)));
    cycle(&mut ctx);
    assert_eq!(sign_in_alerts(&e, "spare").len(), 2, "{}", log_of(&e));
    let status =
        super::sign_in_end::status_lines(&e.store, Some(&e.home), Some("work"), Claude::CacheOnly);
    assert!(
        status
            .iter()
            .any(|l| l.contains("spare") && l.contains(&utc(Some(end)))),
        "{status:?}"
    );
}

#[test]
fn a_pinned_rotator_still_writes_the_alerts() {
    let (e, s, mut ctx) = setup();
    s.answer("live", &at(2 * DAY));
    s.answer("spare", &at(HOUR));
    pin::write(&e.rs, &n("work")).unwrap();
    assert_eq!(pin::read(&e.rs), PinState::Pinned(n("work")));
    cycle(&mut ctx);
    assert_eq!(
        sign_in_alerts(&e, "work").len(),
        1,
        "first cycle: {}",
        log_of(&e)
    );
    assert_eq!(
        sign_in_alerts(&e, "spare").len(),
        2,
        "first cycle: {}",
        log_of(&e)
    );
    cycle(&mut ctx);
    assert_eq!(live_of(&e).as_deref(), Some("work"), "a pin moves nothing");
    assert_eq!(sign_in_alerts(&e, "work").len(), 1, "{}", log_of(&e));
    assert_eq!(sign_in_alerts(&e, "spare").len(), 2, "{}", log_of(&e));
    let l = e.rs.load_ledger().unwrap().unwrap();
    assert!(l.sign_in_end_alerts["work"].days);
    assert!(l.sign_in_end_alerts["spare"].margin);
}

#[test]
fn issue_3808_alert_first_held_discovery_is_unlocked_and_deduplicated() {
    let (e, s, mut ctx) = setup();
    let end = at(2 * DAY);
    s.answer("live", &end);
    s.answer("spare", &end);
    pin::write(&e.rs, &n("work")).unwrap();
    let state = State::new(&e.root).unwrap();
    s.check_lock(&state.dir.join("lock"));
    ctx.identity = counted_identity;
    let discovery_reads = counted_cycle(&mut ctx);
    for (name, who) in [("work", "live"), ("spare", "spare")] {
        let alerts = sign_in_alerts(&e, name);
        assert_eq!(alerts.len(), 1, "first discovery: {}", log_of(&e));
        assert!(alerts[0].contains(&end));
        assert_eq!(s.lock_seen(who), ["free"]);
    }
    let cached_reads = counted_cycle(&mut ctx);
    assert!(
        discovery_reads > cached_reads,
        "first discovery revalidates"
    );
    assert_eq!(counted_cycle(&mut ctx), cached_reads, "cached held cycle");
    ctx.sign_in_claude = Claude::CacheOnly;
    assert_eq!(
        counted_cycle(&mut ctx),
        cached_reads,
        "cache-only held cycle"
    );
    for (name, who) in [("work", "live"), ("spare", "spare")] {
        assert_eq!(sign_in_alerts(&e, name).len(), 1, "deduplicated");
        assert_eq!(s.count(who), 1, "cached after discovery");
    }
    assert_eq!(live_of(&e).as_deref(), Some("work"));
}

#[test]
fn issue_3808_alert_failed_held_discovery_does_not_repeat_identity_scan() {
    let (e, s, mut ctx) = setup();
    s.fail("live");
    s.fail("spare");
    pin::write(&e.rs, &n("work")).unwrap();
    ctx.identity = counted_identity;
    let failed_reads = counted_cycle(&mut ctx);
    assert_eq!(counted_cycle(&mut ctx), failed_reads, "cached failure");
    ctx.sign_in_claude = Claude::CacheOnly;
    assert_eq!(
        counted_cycle(&mut ctx),
        failed_reads,
        "cache-only held cycle"
    );
    assert!(sign_in_alerts(&e, "work").is_empty());
    assert!(sign_in_alerts(&e, "spare").is_empty());
    assert_eq!((s.count("live"), s.count("spare")), (1, 1));
}

#[test]
fn issue_3808_alert_held_discovery_rejects_replaced_login_result() {
    let (e, s, mut ctx) = setup();
    s.answer("spare", &at(DAY));
    s.replace_login("spare", &e.slot("spare"));
    pin::write(&e.rs, &n("work")).unwrap();
    cycle(&mut ctx);
    assert_eq!(s.count("spare"), 1, "end was discovered");
    assert!(sign_in_alerts(&e, "spare").is_empty(), "{}", log_of(&e));
    assert!(
        !e.rs
            .load_ledger()
            .unwrap()
            .unwrap()
            .sign_in_end_alerts
            .contains_key("spare")
    );
}

#[test]
fn an_end_time_that_cannot_be_read_changes_nothing() {
    let (e, s, mut ctx) = setup();
    s.fail("live");
    s.raw("spare", "{\"loggedIn\": true}");
    let unread = ctx_for(&e, Claude::CacheOnly);
    let (with, without) = (snap_of(&e, &ctx), snap_of(&e, &unread));
    assert!(with.sign_in_ends.is_empty());
    assert_eq!(
        (&with.candidates, &with.skips),
        (&without.candidates, &without.skips)
    );
    for live in [(40.0, 10.0), (90.0, 10.0)] {
        LIVE.with(|c| c.set(live));
        let (a, b) = (
            measure(&ctx, &with).unwrap(),
            measure(&unread, &without).unwrap(),
        );
        assert_eq!(a.decision, b.decision);
    }
    LIVE.with(|c| c.set((40.0, 10.0)));
    cycle(&mut ctx);
    assert_eq!(live_of(&e).as_deref(), Some("work"));
    assert!(sign_in_alerts(&e, "spare").is_empty(), "{}", log_of(&e));
    assert!(sign_in_alerts(&e, "work").is_empty(), "{}", log_of(&e));
    let l = e.rs.load_ledger().unwrap().unwrap();
    assert!(l.sign_in_end_alerts.is_empty());
    // A failing `claude` runs once for each change of the login file, not
    // once for each cycle: the failure is kept with its cause.
    cycle(&mut ctx);
    cycle(&mut ctx);
    assert_eq!((s.count("live"), s.count("spare")), (1, 1), "no retry");
    // `profile rotate status` shows the kept cause beside `unknown`.
    let status =
        super::sign_in_end::status_lines(&e.store, Some(&e.home), Some("work"), Claude::CacheOnly);
    for (who, cause) in [
        ("work", "claude auth status exited non-zero"),
        ("spare", "no loginExpiresAt in the output"),
    ] {
        let line = format!("sign-in ends: {who} unknown ({cause})");
        assert!(status.contains(&line), "{line}: {status:?}");
    }
    // A changed login file is read once more.
    let file = e.root.join("spare/.credentials.json");
    let body = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, format!("{body} ")).unwrap();
    cycle(&mut ctx);
    cycle(&mut ctx);
    assert_eq!(s.count("spare"), 2, "once for the changed file");
}

#[test]
fn no_claude_runs_while_the_rotate_lock_is_held() {
    let (e, s, mut ctx) = setup();
    s.answer("spare", &at(2 * DAY));
    let state = State::new(&e.root).unwrap();
    s.check_lock(&state.dir.join("lock"));
    // A snapshot runs under the lock, so it reads the cache only.
    let snap = snapshot(&ctx, &state).unwrap();
    assert!(snap.sign_in_ends.is_empty(), "nothing cached yet");
    assert_eq!((s.count("live"), s.count("spare")), (0, 0));
    // A cycle reads each login once, with the lock free for another taker.
    cycle(&mut ctx);
    for who in ["live", "spare"] {
        assert_eq!(s.lock_seen(who), ["free"], "{who}: {}", log_of(&e));
    }
    // The cycle used what it read: the ALERT for `spare` is written.
    assert_eq!(sign_in_alerts(&e, "spare").len(), 1, "{}", log_of(&e));
    // And the snapshots step 6 takes read it from the cache.
    let snap = snapshot(&ctx, &state).unwrap();
    assert_eq!(snap.sign_in_ends.get("spare"), Some(&(now() + 2 * DAY)));
    // A held cycle reads with the lock released as well.
    let file = e.root.join("spare/.credentials.json");
    let body = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, format!("{body} ")).unwrap();
    pin::write(&e.rs, &n("work")).unwrap();
    cycle(&mut ctx);
    assert_eq!(s.lock_seen("spare"), ["free", "free"], "{}", log_of(&e));
}

#[test]
fn a_bad_alert_record_is_dropped_and_logged_and_the_rotator_runs_on() {
    let (e, s, mut ctx) = setup();
    s.answer("spare", &at(2 * DAY));
    cycle(&mut ctx);
    let mut doc: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&e.rs.ledger).unwrap()).unwrap();
    let alerts = doc["sign_in_end_alerts"].as_object_mut().unwrap();
    assert!(alerts.contains_key("spare"));
    alerts.insert("../bad".into(), alerts["spare"].clone());
    alerts.insert("odd".into(), serde_json::json!("not a record"));
    std::fs::write(&e.rs.ledger, serde_json::to_vec(&doc).unwrap()).unwrap();
    let l = e.rs.load_ledger().unwrap().unwrap();
    let names: Vec<&String> = l.sign_in_end_alerts.keys().collect();
    assert_eq!(names, ["spare"], "the good record is kept");
    let before = sign_in_alerts(&e, "spare").len();
    cycle(&mut ctx);
    cycle(&mut ctx);
    assert_eq!(sign_in_alerts(&e, "spare").len(), before, "no ALERT again");
    let log = log_of(&e);
    let line = "skip: sign-in end ALERT record: dropped 2 entries it cannot use (odd, 1 without \
                a valid profile name); the rest of the rotate ledger is kept";
    assert_eq!(log.lines().filter(|l| l.contains(line)).count(), 1, "{log}");
    assert!(!log.contains("../bad"), "an invalid name is not shown");
    let raw = std::fs::read_to_string(&e.rs.ledger).unwrap();
    assert!(!raw.contains("../bad") && !raw.contains("not a record"));
}

#[test]
fn rotate_status_shows_each_end_time_and_no_token_is_kept() {
    let (e, s, mut ctx) = setup();
    let end = at(2 * DAY);
    s.answer("spare", &end);
    cycle(&mut ctx);
    // `profile rotate status` reads only what the cycle kept.
    let status = || {
        super::sign_in_end::status_lines(&e.store, Some(&e.home), Some("work"), Claude::CacheOnly)
    };
    // Each line's last two words: the profile and its end time.
    let pairs = |lines: &[String]| -> Vec<(String, String)> {
        lines
            .iter()
            .map(|l| {
                let mut w = l.split_whitespace().rev();
                let time = w.next().unwrap_or_default().to_string();
                (w.next().unwrap_or_default().to_string(), time)
            })
            .collect()
    };
    let lines = status();
    assert_eq!(
        pairs(&lines),
        [
            ("spare".to_string(), end.clone()),
            ("work".to_string(), at(30 * DAY)),
        ]
    );
    assert_eq!(s.count("spare"), 1, "status read the cache");
    // A changed login file is unknown to status until a cycle reads it.
    login(&e.slot("spare"));
    let lines = status();
    let unknown = ("spare".to_string(), "unknown".to_string());
    assert_eq!(pairs(&lines)[0], unknown);
    assert_eq!(s.count("spare"), 1, "status starts no claude");
    s.fail("spare");
    cycle(&mut ctx);
    let failed = "sign-in ends: spare unknown (claude auth status exited non-zero)";
    assert_eq!(status()[0], failed, "the kept cause shows beside unknown");
    let ledger = std::fs::read_to_string(&e.rs.ledger).unwrap();
    let cache = std::fs::read_to_string(cache_path(&e.root)).unwrap();
    for text in [log_of(&e), ledger, cache, lines.join("\n")] {
        assert!(!text.contains(SENTINEL), "a token was shown or kept");
    }
}

fn resolve(flag: (Option<&str>, Option<&str>), env: &[(&str, &str)]) -> Result<Settings, String> {
    let tune = super::TuneFlags {
        sign_in_end_margin: flag.0.map(str::to_string),
        sign_in_end_alert_days: flag.1.map(str::to_string),
        ..Default::default()
    };
    let env: Vec<(String, OsString)> = env.iter().map(|(k, v)| (k.to_string(), v.into())).collect();
    let get = |k: &str| env.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
    settings::resolve(&tune, None, &get).map_err(|e| e.to_string())
}

#[test]
fn the_flags_take_their_defaults_forms_and_ranges() {
    let s = resolve((None, None), &[]).unwrap();
    assert_eq!((s.sign_in_end_margin, s.sign_in_end_alert_days), (7200, 3));
    let cases = [
        ("0", 0),
        ("45", 45),
        ("90s", 90),
        ("90m", 5400),
        ("3h", 10_800),
        ("30d", 2_592_000),
    ];
    for (raw, secs) in cases {
        assert_eq!(
            resolve((Some(raw), None), &[]).unwrap().sign_in_end_margin,
            secs
        );
    }
    let var = [("AMPLIHACK_ROTATE_SIGN_IN_END_MARGIN", "1h")];
    assert_eq!(
        resolve((None, None), &var).unwrap().sign_in_end_margin,
        3600
    );
    assert_eq!(
        resolve((None, Some("0")), &[])
            .unwrap()
            .sign_in_end_alert_days,
        0
    );
    let days = [("AMPLIHACK_ROTATE_SIGN_IN_END_ALERT_DAYS", "7")];
    assert_eq!(
        resolve((None, None), &days).unwrap().sign_in_end_alert_days,
        7
    );
    let args = s.to_args(false);
    let pair = |f: &str| {
        args.iter()
            .position(|a| a == f)
            .map(|i| args[i + 1].clone())
    };
    assert_eq!(pair("--sign-in-end-margin").as_deref(), Some("7200"));
    assert_eq!(pair("--sign-in-end-alert-days").as_deref(), Some("3"));
}

#[test]
fn an_invalid_value_fails_naming_its_flag_or_variable() {
    for raw in ["", "2x", "h", "-1", "31d", "1.5h", "2 h"] {
        let err = resolve((Some(raw), None), &[]).unwrap_err();
        assert!(err.contains("--sign-in-end-margin"), "{raw}: {err}");
    }
    for raw in ["366", "x", "-1"] {
        let err = resolve((None, Some(raw)), &[]).unwrap_err();
        assert!(err.contains("--sign-in-end-alert-days"), "{raw}: {err}");
    }
    let var = [("AMPLIHACK_ROTATE_SIGN_IN_END_MARGIN", "soon")];
    let err = resolve((None, None), &var).unwrap_err();
    assert!(err.contains("AMPLIHACK_ROTATE_SIGN_IN_END_MARGIN"), "{err}");
    let var = [("AMPLIHACK_ROTATE_SIGN_IN_END_ALERT_DAYS", "400")];
    let err = resolve((None, None), &var).unwrap_err();
    assert!(
        err.contains("AMPLIHACK_ROTATE_SIGN_IN_END_ALERT_DAYS"),
        "{err}"
    );
}

#[test]
fn a_full_alert_record_passes_over_a_new_login_and_the_ledger_still_loads() {
    let (e, s, mut ctx) = setup();
    s.answer("spare", &at(2 * DAY));
    cycle(&mut ctx);
    let mut l = e.rs.load_ledger().unwrap().unwrap();
    l.sign_in_end_alerts.clear();
    let rec = super::sign_in_end::SignInEndAlert {
        end: now() + DAY,
        days: true,
        margin: false,
    };
    for i in 0..super::ledger::MAX_RECORDS {
        let name = format!("p{i:03}");
        std::fs::create_dir(e.root.join(&name)).unwrap();
        l.sign_in_end_alerts.insert(name, rec);
    }
    e.rs.save_ledger(&l).unwrap();
    let before = sign_in_alerts(&e, "spare").len();
    cycle(&mut ctx);
    let l = e.rs.load_ledger().unwrap().unwrap();
    assert_eq!(l.sign_in_end_alerts.len(), super::ledger::MAX_RECORDS);
    assert!(!l.sign_in_end_alerts.contains_key("spare"));
    assert_eq!(
        sign_in_alerts(&e, "spare").len(),
        before,
        "nothing unrecorded"
    );
    let note = format!(
        "sign-in end: {} records held; no ALERT for spare",
        super::ledger::MAX_RECORDS
    );
    let log = log_of(&e);
    assert_eq!(
        log.lines().filter(|l| l.contains(&note)).count(),
        1,
        "the login passed over is named once: {log}"
    );
}

#[test]
fn a_cache_that_cannot_be_written_is_logged_by_the_cycle() {
    let (e, s, mut ctx) = setup();
    s.answer("spare", &at(20 * DAY));
    // A folder where the cache file goes: every write of it fails.
    let path = cache_path(&e.root);
    fs::create_dir_all(&path).unwrap();
    cycle(&mut ctx);
    cycle(&mut ctx);
    let line = format!("sign-in end cache not written: {}: ", path.display());
    let log = log_of(&e);
    assert_eq!(log.matches(&line).count(), 2, "once for each cycle: {log}");
    // Nothing is kept, so each cycle reads again; the line says why.
    assert_eq!(s.count("spare"), 2);
}

/// `measure`, after `spare` signs in again: its login file changes once
/// the unlocked read has kept the end time of the sign-in it replaced.
fn measure_after_spare_signs_in(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    login(&ctx.store.root().join("spare/.credentials.json"));
    measure(ctx, snap)
}

#[test]
fn the_alerts_come_from_the_end_times_read_under_the_lock() {
    let (e, s, mut ctx) = setup();
    let old = now() + 2 * DAY;
    s.answer("spare", &utc(Some(old)));
    ctx.measure = Some(measure_after_spare_signs_in);
    cycle(&mut ctx);
    // The time read with the lock released belongs to a login file that
    // is gone by step 6, so no ALERT names it.
    assert!(sign_in_alerts(&e, "spare").is_empty());
    assert!(
        !e.rs
            .load_ledger()
            .unwrap()
            .unwrap()
            .sign_in_end_alerts
            .contains_key("spare")
    );
    // The next cycle reads the new file and writes its ALERT.
    ctx.measure = Some(measure);
    let new = now() + 3 * DAY;
    s.answer("spare", &utc(Some(new)));
    cycle(&mut ctx);
    let alerts = sign_in_alerts(&e, "spare");
    assert_eq!(alerts.len(), 1, "{alerts:?}");
    assert!(alerts[0].contains(&utc(Some(new))), "{alerts:?}");
}
