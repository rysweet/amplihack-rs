//! Issue #3968: a candidate login whose short token lapses after the cycle
//! took its clock was passed over as `no account` with a bare `token
//! expired` alert, and no refresh was sent. The renewal check compared the
//! token's `expiresAt` with the cycle clock, which counts whole seconds and
//! is taken once before the candidates are read; the identity read compares
//! it with the UTC clock at the moment of the read. A token that lapsed in
//! between was too new to renew and too old to read.
//!
//! The cycle now renews such a login once, through the same refresh, before
//! it passes it over. The live login and a leased one are never renewed by
//! the snapshot. A renewal that fails leaves the login out with its own
//! alert, and the per-cycle renewal limit still holds.
//!
//! The refresh is the real `usage_direct::refresh_expired_noted`, answered by
//! a stand-in token server (`FakeHttp::scripted`), with the UTC clock the
//! real refresh uses. The cycle clock is a stand-in fixed at the second the
//! test starts in. The identity read is the fixture reader behind the same
//! expiry check the real read makes. Profiles are invented, every login
//! lives in a temporary profile root and nothing reaches a real endpoint.

use crate::commands::profile::auto_switch::kit::State;
use crate::commands::profile::rotate::cycle::{Ctx, Mode, run_cycle};
use crate::commands::profile::rotate::identify::{Account, Skip};
use crate::commands::profile::rotate::observe::{Measurement, Snap, decide_measured, snapshot};
use crate::commands::profile::rotate::tests::tests_fixture_identity;
use crate::commands::profile::rotate::tests_issue_1870::rd;
use crate::commands::profile::rotate::tests_revalidate_cause::{ctx_with, log_of, probes_for};
use crate::commands::profile::rotate::tests_swap::{CREDS, Env, env, json, login, n, private};
use crate::commands::profile::tests_fake_http::{FakeHttp, Reply};
use crate::commands::profile::usage_direct::{self, Endpoints, Request, reason};
use crate::test_support::virtual_clock::VirtualClock;
use serde_json::json;
use std::cell::{Cell, RefCell};
use std::ffi::OsStr;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::time::Duration;

const OLD_ACCESS: &str = "FAKE-ACCESS-3968-old";
const OLD_REFRESH: &str = "FAKE-REFRESH-3968-old";
const NEW_ACCESS: &str = "FAKE-ACCESS-3968-new";
const NEW_REFRESH: &str = "FAKE-REFRESH-3968-new";
const TOKEN_PATH: &str = "/v1/oauth/token";
static NO_CANCEL: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// The cycle clock: whole epoch seconds, fixed for the test.
    static CYCLE_SECS: Cell<i64> = const { Cell::new(0) };
    /// The status the stand-in token server answers a refresh with.
    static ANSWER: Cell<u16> = const { Cell::new(200) };
    /// The folder of each refresh POST the stand-in server received.
    static POSTS: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
}

fn cycle_now() -> i64 {
    CYCLE_SECS.with(Cell::get)
}

fn utc_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// The rotator's refresh (`refresh_direct`), with the stand-in server in
/// place of the environment's endpoints. Like `refresh_direct`, it takes
/// its `now_ms` from the UTC clock.
fn stand_in_refresh(root: &Path, dir: &Path) -> Result<bool, usage_direct::Refused> {
    let status = ANSWER.with(Cell::get);
    let fake = FakeHttp::scripted(move |s, _| {
        assert_eq!(s.path, TOKEN_PATH, "only the token endpoint is called");
        match status {
            200 => Reply::json(
                200,
                &json!({"access_token": NEW_ACCESS, "refresh_token": NEW_REFRESH, "expires_in": 28_800}),
            ),
            code => Reply::json(code, &json!({"error": "invalid_grant"})),
        }
    });
    let (ep, warnings) = Endpoints::resolve(
        Some(OsStr::new(&fake.base())),
        Some(OsStr::new(&fake.token_url())),
    );
    assert!(warnings.is_empty());
    let journals = [root.join(".auto-switch.d").join("journal.json")];
    let req = Request {
        creds_dir: dir,
        journals: &journals,
        allow_refresh: true,
        cancel: &NO_CANCEL,
        timeout: Duration::from_secs(10),
        now_ms: utc_ms(),
    };
    let clock = VirtualClock::shared();
    let counter = AtomicUsize::new(0);
    let ctx =
        usage_direct::Ctx::new(&*clock, &counter, Duration::from_secs(120)).with_transport(&fake);
    let result = usage_direct::refresh_expired_noted(&ep, &req, &ctx);
    for _ in 0..fake.count("POST", TOKEN_PATH) {
        POSTS.with(|p| p.borrow_mut().push(dir.to_path_buf()));
    }
    result
}

/// The identity read: the expiry check `usage_direct::account_with` makes,
/// on the UTC clock at the moment of the read, then the fixture reader.
fn read(dir: &Path) -> Result<Account, &'static str> {
    let expires = json(&dir.join(CREDS))["claudeAiOauth"]["expiresAt"].as_i64();
    if expires.is_some_and(|at| at <= utc_ms()) {
        return Err(reason::EXPIRED);
    }
    tests_fixture_identity::read(dir)
}

fn measure(ctx: &Ctx, snap: &Snap) -> Result<Measurement, crate::commands::profile::ProfileError> {
    let probes = probes_for(snap, &[("spare", rd(10.0, 10.0, None))]);
    decide_measured(ctx, snap, rd(10.0, 10.0, None), probes, (ctx.now)())
}

/// The fixture and its rotator context, with the stand-in server answering
/// a refresh with `answer`. The cycle clock is fixed at the current second.
fn setup(answer: u16) -> (Env, Ctx) {
    CYCLE_SECS.with(|c| c.set(utc_ms().div_euclid(1000)));
    ANSWER.with(|c| c.set(answer));
    POSTS.with(|p| p.borrow_mut().clear());
    let e = env();
    let mut ctx = ctx_with(&e, measure);
    ctx.pause = |_| {};
    ctx.now = cycle_now;
    ctx.identity = read;
    ctx.refresh = stand_in_refresh;
    (e, ctx)
}

/// Adds profile `name` with a login of its own fixture identity.
fn add_profile(e: &Env, name: &str) {
    e.store.add(&n(name)).unwrap();
    let dir = e.root.join(name);
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    private(
        &dir.join(".claude.json"),
        &json!({"oauthAccount": {"accountUuid": format!("u-{name}"), "emailAddress": format!("{name}@example.com")}})
            .to_string(),
    );
    login(&dir.join(CREDS));
}

/// Gives the login at `path` an access token whose `expiresAt` is `at`
/// (epoch milliseconds), with a refresh token when `refresh` is set.
fn expire_at(path: &Path, at: i64, refresh: bool) {
    let mut doc = json(path);
    let oauth = doc["claudeAiOauth"].as_object_mut().unwrap();
    oauth.insert("accessToken".into(), OLD_ACCESS.into());
    oauth.insert("expiresAt".into(), at.into());
    if refresh {
        oauth.insert("refreshToken".into(), OLD_REFRESH.into());
    } else {
        oauth.remove("refreshToken");
    }
    private(path, &doc.to_string());
}

/// Gives the login at `path` a token that lapses one millisecond into the
/// cycle clock's second, and waits on the UTC clock until it has lapsed.
/// The cycle clock still reads the second the token lapsed in.
fn lapse_within_the_cycle_second(path: &Path, refresh: bool) {
    let at = cycle_now() * 1000 + 1;
    expire_at(path, at, refresh);
    while utc_ms() <= at {
        std::hint::spin_loop();
    }
}

/// Makes `lent` a login leased to another folder in the auto-switch ledger.
fn lease(e: &Env, lent: &str, host: &str) {
    let state = State::new(&e.root).unwrap();
    let mut ledger = state.load_ledger().unwrap();
    ledger.hosts.insert(
        host.into(),
        serde_json::from_value(json!({
            "live": lent, "swapped_at": cycle_now(), "pre_swap_fingerprint": null
        }))
        .unwrap(),
    );
    state.save_ledger(&ledger).unwrap();
}

fn take_snapshot(e: &Env, ctx: &Ctx) -> Snap {
    snapshot(ctx, &State::new(&e.root).unwrap()).unwrap()
}

fn skip_of(snap: &Snap, name: &str) -> Option<Skip> {
    snap.skips
        .iter()
        .find(|(s, _)| s == &n(name))
        .map(|(_, k)| *k)
}

fn posts_for(dir: &Path) -> usize {
    POSTS.with(|p| p.borrow().iter().filter(|d| *d == dir).count())
}

fn all_posts() -> usize {
    POSTS.with(|p| p.borrow().len())
}

/// The rotate log's alert lines that name `name`.
fn alerts_for(e: &Env, name: &str) -> Vec<String> {
    log_of(e)
        .lines()
        .filter(|l| {
            l.contains("ALERT:")
                && l.split_whitespace()
                    .any(|w| w.trim_end_matches(':') == name)
        })
        .map(str::to_string)
        .collect()
}

fn assert_no_token_text(e: &Env) {
    let log = log_of(e);
    for token in [OLD_ACCESS, OLD_REFRESH, NEW_ACCESS, NEW_REFRESH] {
        assert!(!log.contains(token), "a token reached the rotate log");
    }
}

/// (a) A lapsed, non-live, unleased login with a usable refresh token is
/// renewed once, read in the same cycle and is a candidate.
#[test]
fn a_token_that_lapses_within_the_cycle_second_is_renewed_and_a_candidate() {
    let (e, ctx) = setup(200);
    let dir = e.root.join("spare");
    lapse_within_the_cycle_second(&e.slot("spare"), true);
    let snap = take_snapshot(&e, &ctx);
    assert_eq!(posts_for(&dir), 1, "one refresh of the lapsed login");
    assert!(snap.candidates.contains(&n("spare")), "{:?}", snap.skips);
    assert_eq!(skip_of(&snap, "spare"), None, "no `no account` skip");
    assert!(snap.measured_account(&n("spare")).is_some());
    assert!(
        !snap
            .candidate_refusals
            .iter()
            .any(|(c, _)| c == &n("spare")),
        "no refusal, so no `token expired` alert"
    );
    let saved = json(&e.slot("spare"));
    assert!(saved["claudeAiOauth"]["expiresAt"].as_i64().unwrap() > utc_ms());
    assert_no_token_text(&e);
}

/// (a) The same through a whole watch cycle: no `no account` skip line and
/// no `token expired` alert for the renewed login.
#[test]
fn a_watch_cycle_renews_the_lapsed_login_and_alerts_nothing_for_it() {
    let (e, mut ctx) = setup(200);
    lapse_within_the_cycle_second(&e.slot("spare"), true);
    run_cycle(&mut ctx, Mode::Watch).unwrap();
    assert_eq!(posts_for(&e.root.join("spare")), 1);
    let log = log_of(&e);
    assert!(!log.contains("skip: spare (no account)"), "{log}");
    assert!(alerts_for(&e, "spare").is_empty(), "{log}");
    assert!(!log.contains("for profile spare: token expired"), "{log}");
    assert_no_token_text(&e);
}

/// (b) The snapshot sends no refresh for the live login or for a leased
/// one, whose tokens have lapsed the same way. Their skips are unchanged.
#[test]
fn the_live_login_and_a_leased_login_are_never_renewed_by_the_snapshot() {
    let (e, ctx) = setup(200);
    add_profile(&e, "lent");
    add_profile(&e, "host");
    lease(&e, "lent", "host");
    for path in [e.live(), e.slot("lent")] {
        expire_at(&path, cycle_now() * 1000 + 1, true);
    }
    lapse_within_the_cycle_second(&e.slot("spare"), true);
    let snap = take_snapshot(&e, &ctx);
    assert!(!snap.candidates.contains(&n("work")), "{:?}", snap.skips);
    assert_eq!(skip_of(&snap, "lent"), Some(Skip::Leased));
    assert_eq!(posts_for(&e.home.join(".claude")), 0, "the live login");
    assert_eq!(posts_for(&e.root.join("lent")), 0, "the leased login");
    assert_eq!(all_posts(), 1, "only the unleased candidate is renewed");
    assert!(snap.candidates.contains(&n("spare")));
}

/// (c) A refresh the token server rejects leaves the login out as `needs
/// sign-in`, with the alert that names it and the cause. The other
/// candidates are still read.
#[test]
fn a_rejected_renewal_needs_sign_in_and_names_the_login() {
    let (e, mut ctx) = setup(400);
    add_profile(&e, "plain");
    lapse_within_the_cycle_second(&e.slot("spare"), true);
    let snap = take_snapshot(&e, &ctx);
    assert_eq!(posts_for(&e.root.join("spare")), 1);
    assert_eq!(skip_of(&snap, "spare"), Some(Skip::NeedsSignIn));
    assert!(
        snap.candidate_refusals
            .contains(&(n("spare"), reason::REFRESH_REJECTED))
    );
    assert!(snap.candidates.contains(&n("plain")), "{:?}", snap.skips);
    ctx.identity_budget.reset();
    run_cycle(&mut ctx, Mode::Watch).unwrap();
    let alerts = alerts_for(&e, "spare");
    assert_eq!(alerts.len(), 1, "{alerts:?}");
    assert!(
        alerts[0].contains(
            "ALERT: profile spare needs sign-in: identity read: refresh rejected (http 400)"
        ),
        "{alerts:?}"
    );
    assert_no_token_text(&e);
}

/// (c) A lapsed login with no refresh token sends nothing and needs sign-in.
#[test]
fn a_lapsed_login_with_no_refresh_token_needs_sign_in_and_sends_nothing() {
    let (e, mut ctx) = setup(200);
    lapse_within_the_cycle_second(&e.slot("spare"), false);
    let snap = take_snapshot(&e, &ctx);
    assert_eq!(all_posts(), 0, "no request is sent");
    assert_eq!(skip_of(&snap, "spare"), Some(Skip::NeedsSignIn));
    assert!(
        snap.candidate_refusals
            .contains(&(n("spare"), reason::NO_REFRESH_TOKEN))
    );
    ctx.identity_budget.reset();
    run_cycle(&mut ctx, Mode::Watch).unwrap();
    let alerts = alerts_for(&e, "spare");
    assert_eq!(alerts.len(), 1, "{alerts:?}");
    assert!(
        alerts[0].contains("ALERT: profile spare needs sign-in: identity read: no refresh token"),
        "{alerts:?}"
    );
}

/// (c) Any other failed renewal keeps the `no account` skip, and the alert
/// names the profile and the refresh's cause, never a bare `token expired`.
#[test]
fn another_failed_renewal_stays_no_account_and_the_alert_names_its_cause() {
    let (e, mut ctx) = setup(503);
    add_profile(&e, "plain");
    lapse_within_the_cycle_second(&e.slot("spare"), true);
    let snap = take_snapshot(&e, &ctx);
    assert_eq!(posts_for(&e.root.join("spare")), 1);
    assert_eq!(skip_of(&snap, "spare"), Some(Skip::NoAccount));
    assert!(
        snap.candidate_refusals
            .contains(&(n("spare"), reason::REFRESH_NOT_SAVED))
    );
    assert!(snap.candidates.contains(&n("plain")), "{:?}", snap.skips);
    ctx.identity_budget.reset();
    run_cycle(&mut ctx, Mode::Watch).unwrap();
    let alerts = alerts_for(&e, "spare");
    assert_eq!(alerts.len(), 1, "{alerts:?}");
    assert!(
        alerts[0]
            .contains("trusted login identity unavailable for profile spare: refresh not saved"),
        "{alerts:?}"
    );
    assert!(!alerts[0].contains(reason::EXPIRED), "{alerts:?}");
}

/// (d) The per-cycle limit holds: a second snapshot of the same cycle sends
/// no second refresh for the folder, whether the first renewal worked or
/// failed.
#[test]
fn a_second_snapshot_of_the_cycle_sends_no_second_refresh() {
    for answer in [200, 503] {
        let (e, ctx) = setup(answer);
        let dir = e.root.join("spare");
        lapse_within_the_cycle_second(&e.slot("spare"), true);
        let first = take_snapshot(&e, &ctx);
        let again = take_snapshot(&e, &ctx);
        assert_eq!(
            posts_for(&dir),
            1,
            "answer {answer}: one refresh in the cycle"
        );
        assert_eq!(
            first.candidates.contains(&n("spare")),
            again.candidates.contains(&n("spare")),
            "answer {answer}"
        );
    }
}

/// A refresh that reports success and leaves the token as it was, as a
/// token server answering with an expiry already past would. It records the
/// POST it stands for.
fn refresh_leaving_it_lapsed(_root: &Path, dir: &Path) -> Result<bool, usage_direct::Refused> {
    POSTS.with(|p| p.borrow_mut().push(dir.to_path_buf()));
    Ok(true)
}

/// (d) The limit holds within one read: a folder renewed earlier in the
/// identity step whose token is found lapsed again is not renewed a second
/// time. It is left out with `token expired`, after one refresh.
#[test]
fn a_renewal_that_leaves_the_token_lapsed_is_not_repeated_in_the_read() {
    let (e, mut ctx) = setup(200);
    ctx.refresh = refresh_leaving_it_lapsed;
    let dir = e.root.join("spare");
    expire_at(&e.slot("spare"), cycle_now() * 1000 - 60_000, true);
    let snap = take_snapshot(&e, &ctx);
    assert_eq!(posts_for(&dir), 1, "one refresh of the folder in the cycle");
    assert_eq!(skip_of(&snap, "spare"), Some(Skip::NoAccount));
    assert!(
        snap.candidate_refusals
            .contains(&(n("spare"), reason::EXPIRED)),
        "{:?}",
        snap.candidate_refusals
    );
}

/// Review of #3970: the race this change closes costs at most one cycle.
/// A login whose token lapsed within the first cycle's second is a
/// candidate after the next watch cycle, whose clock is taken after the
/// lapse, and the two cycles send exactly one refresh between them. Without
/// the change the first cycle skips it and the second renews it; with it,
/// the first renews it and the second sends nothing. Either way the login
/// is not held out across cycles by this race.
#[test]
fn the_next_watch_cycle_has_the_lapsed_login_as_a_candidate() {
    let (e, mut ctx) = setup(200);
    let dir = e.root.join("spare");
    lapse_within_the_cycle_second(&e.slot("spare"), true);
    run_cycle(&mut ctx, Mode::Watch).unwrap();
    let first = cycle_now();
    while utc_ms().div_euclid(1000) <= first {
        std::thread::sleep(Duration::from_millis(5));
    }
    CYCLE_SECS.with(|c| c.set(utc_ms().div_euclid(1000)));
    run_cycle(&mut ctx, Mode::Watch).unwrap();
    let snap = take_snapshot(&e, &ctx);
    assert!(snap.candidates.contains(&n("spare")), "{:?}", snap.skips);
    assert_eq!(skip_of(&snap, "spare"), None);
    assert_eq!(posts_for(&dir), 1, "one refresh across the two cycles");
    assert_no_token_text(&e);
}

/// Moves the cycle clock to the next whole second of the UTC clock, as the
/// next `--interval` cycle of the same watch process takes it.
fn next_cycle_second() {
    let last = cycle_now();
    while utc_ms().div_euclid(1000) <= last {
        std::thread::sleep(Duration::from_millis(5));
    }
    CYCLE_SECS.with(|c| c.set(utc_ms().div_euclid(1000)));
}

/// The rotate log's `cycle` lines.
fn cycle_lines(e: &Env) -> Vec<String> {
    log_of(e)
        .lines()
        .filter(|l| l.contains(" cycle "))
        .map(str::to_string)
        .collect()
}

/// The maintainer's rotate log: a login whose token lapses once is passed
/// over with one alert, and no later cycle alerts for it again. In the same
/// watch process, with no re-exec, the next interval cycle after which a
/// refresh succeeds renews it once, reads its identity and has it among the
/// candidates again: the decision has a reading for it and its entry is on
/// the cycle line. Nothing holds a `no account` result across cycles, and
/// the unbound-read gate plays no part. A login back among the candidates
/// writes no alert and no skip line, so the log shows its return only by
/// its entry on the cycle line.
#[test]
fn a_login_whose_renewal_failed_once_is_back_in_the_next_interval_cycle() {
    let (e, mut ctx) = setup(503);
    let dir = e.root.join("spare");
    lapse_within_the_cycle_second(&e.slot("spare"), true);
    run_cycle(&mut ctx, Mode::Watch).unwrap();
    let log = log_of(&e);
    assert_eq!(posts_for(&dir), 1, "{log}");
    assert_eq!(alerts_for(&e, "spare").len(), 1, "{log}");
    assert!(log.contains("skip: spare (no account)"), "{log}");
    let first_cycles = cycle_lines(&e).len();
    assert!(
        !cycle_lines(&e).iter().any(|l| l.contains("spare:")),
        "a login left out is not on the cycle line: {log}"
    );

    ANSWER.with(|c| c.set(200));
    next_cycle_second();
    run_cycle(&mut ctx, Mode::Watch).unwrap();
    let log = log_of(&e);
    assert_eq!(posts_for(&dir), 2, "one refresh in each of the two cycles");
    assert_eq!(alerts_for(&e, "spare").len(), 1, "no second alert: {log}");
    assert_eq!(log.matches("skip: spare (no account)").count(), 1, "{log}");
    let saved = json(&e.slot("spare"));
    assert!(saved["claudeAiOauth"]["expiresAt"].as_i64().unwrap() > utc_ms());
    let cycles = cycle_lines(&e);
    assert!(cycles.len() > first_cycles, "{log}");
    assert!(
        cycles[first_cycles..].iter().any(|l| l.contains("spare:")),
        "the renewed login is on the next cycle line: {log}"
    );
    let snap = take_snapshot(&e, &ctx);
    assert!(snap.candidates.contains(&n("spare")), "{:?}", snap.skips);
    assert!(snap.measured_account(&n("spare")).is_some());

    next_cycle_second();
    run_cycle(&mut ctx, Mode::Watch).unwrap();
    assert_eq!(posts_for(&dir), 2, "a renewed token is not refreshed again");
    assert_eq!(alerts_for(&e, "spare").len(), 1, "{}", log_of(&e));
    assert_no_token_text(&e);
}
