//! Issue #2378: a candidate login whose access token has expired is renewed
//! once, through the usage read's refresh under `.oauth_refresh.lock`,
//! before its identity is read; one that cannot be renewed is skipped as
//! `needs sign-in`, alerted once per cycle and counted apart from unknown.
//!
//! The refresh is the real `usage_direct::refresh_expired_noted`, answered by
//! a stand-in token server (`FakeHttp::scripted`) on a stand-in clock. The
//! identity read is the fixture reader. Profiles are invented, every login
//! lives in a temporary profile root and nothing reaches a real endpoint.

use crate::commands::profile::auto_switch::kit::State;
use crate::commands::profile::rotate::cycle::{Ctx, Mode, run_cycle};
use crate::commands::profile::rotate::decide::target_msg::tally;
use crate::commands::profile::rotate::decide::target_seen::{Basis, Extra, build};
use crate::commands::profile::rotate::identify::{Account, Skip};
use crate::commands::profile::rotate::measure::ProbeLabel;
use crate::commands::profile::rotate::observe::{Measurement, Snap, decide_measured, snapshot};
use crate::commands::profile::rotate::switch::{Switched, switch_in};
use crate::commands::profile::rotate::tests::tests_fixture_identity;
use crate::commands::profile::rotate::tests_issue_1870::rd;
use crate::commands::profile::rotate::tests_revalidate_cause::{ctx_with, log_of, probes_for};
use crate::commands::profile::rotate::tests_swap::{CREDS, Env, env, json, login, n, private};
use crate::commands::profile::tests_fake_http::{FakeHttp, Reply};
use crate::commands::profile::usage_direct::{self, Endpoints, Request, reason};
use crate::test_support::virtual_clock::VirtualClock;
use serde_json::json;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const OLD_ACCESS: &str = "FAKE-ACCESS-2378-old";
const OLD_REFRESH: &str = "FAKE-REFRESH-2378-old";
const NEW_ACCESS: &str = "FAKE-ACCESS-2378-new";
const NEW_REFRESH: &str = "FAKE-REFRESH-2378-new";
const TOKEN_PATH: &str = "/v1/oauth/token";
static NO_CANCEL: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// The stand-in clock's wall time, in epoch seconds.
    static NOW: Cell<i64> = const { Cell::new(0) };
    /// The status the stand-in token server answers a refresh with.
    static ANSWER: Cell<u16> = const { Cell::new(200) };
    /// Each refresh POST the stand-in server received, with whether the
    /// login's `.oauth_refresh.lock` was held when it arrived.
    static POSTS: RefCell<Vec<(PathBuf, bool)>> = const { RefCell::new(Vec::new()) };
    /// Each identity read of a profile folder.
    static READS: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
}

fn now() -> i64 {
    NOW.with(Cell::get)
}

/// The rotator's refresh, with the stand-in server and clock in place of
/// the environment's endpoints and the system clock.
fn stand_in_refresh(root: &Path, dir: &Path) -> Result<bool, usage_direct::Refused> {
    let status = ANSWER.with(Cell::get);
    let lock = dir.join(".oauth_refresh.lock");
    let held = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&held);
    let fake = FakeHttp::scripted(move |s, _| {
        assert_eq!(s.path, TOKEN_PATH, "only the token endpoint is called");
        seen.lock().unwrap().push(lock.exists());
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
        now_ms: now() * 1000,
    };
    let clock = VirtualClock::shared();
    let counter = AtomicUsize::new(0);
    let ctx =
        usage_direct::Ctx::new(&*clock, &counter, Duration::from_secs(120)).with_transport(&fake);
    let result = usage_direct::refresh_expired_noted(&ep, &req, &ctx);
    assert_eq!(
        counter.load(Ordering::SeqCst),
        0,
        "the refresh count is released"
    );
    for was_held in held.lock().unwrap().iter() {
        POSTS.with(|p| p.borrow_mut().push((dir.to_path_buf(), *was_held)));
    }
    result
}

fn read(dir: &Path) -> Result<Account, &'static str> {
    READS.with(|r| r.borrow_mut().push(dir.to_path_buf()));
    tests_fixture_identity::read(dir)
}

fn measure(ctx: &Ctx, snap: &Snap) -> Result<Measurement, crate::commands::profile::ProfileError> {
    let probes = probes_for(snap, &[("spare", rd(10.0, 10.0, None))]);
    decide_measured(ctx, snap, rd(10.0, 10.0, None), probes, (ctx.now)())
}

/// The fixture, its rotator context, and the stand-in server answering a
/// refresh with `answer`. `spare`'s token expired an hour ago; `refresh`
/// says whether its record holds a refresh token.
fn setup(answer: u16, refresh: bool) -> (Env, Ctx) {
    NOW.with(|c| c.set(chrono::Utc::now().timestamp()));
    ANSWER.with(|c| c.set(answer));
    POSTS.with(|p| p.borrow_mut().clear());
    READS.with(|r| r.borrow_mut().clear());
    let e = env();
    expire(&e.slot("spare"), refresh);
    let mut ctx = ctx_with(&e, measure);
    ctx.pause = |_| {};
    ctx.now = now;
    ctx.identity = read;
    ctx.refresh = stand_in_refresh;
    (e, ctx)
}

/// Gives the login at `path` an access token that expired an hour before
/// the stand-in clock, keeping its fixture identity.
fn expire(path: &Path, refresh: bool) {
    let mut doc = json(path);
    let oauth = doc["claudeAiOauth"].as_object_mut().unwrap();
    oauth.insert("accessToken".into(), OLD_ACCESS.into());
    oauth.insert("expiresAt".into(), ((now() - 3600) * 1000).into());
    if refresh {
        oauth.insert("refreshToken".into(), OLD_REFRESH.into());
    }
    private(path, &doc.to_string());
}

fn first_snapshot(e: &Env, ctx: &Ctx) -> Snap {
    snapshot(ctx, &State::new(&e.root).unwrap()).unwrap()
}

fn skip_of(snap: &Snap, name: &str) -> Option<Skip> {
    snap.skips
        .iter()
        .find(|(s, _)| s == &n(name))
        .map(|(_, k)| *k)
}

fn posts() -> Vec<(PathBuf, bool)> {
    POSTS.with(|p| p.borrow().clone())
}

fn reads_of(dir: &Path) -> usize {
    READS.with(|r| r.borrow().iter().filter(|d| *d == dir).count())
}

/// The alert lines of the rotate log that name `name`.
fn alerts_for(e: &Env, name: &str) -> usize {
    log_of(e)
        .lines()
        .filter(|l| l.contains("ALERT:") && l.split_whitespace().any(|w| w == name))
        .count()
}

/// The HTTP status of the refresh answer that the `needs sign-in` alert
/// for `name` gives, if it gives one.
fn alert_status(e: &Env, name: &str) -> Option<u16> {
    let log = log_of(e);
    let line = log
        .lines()
        .find(|l| l.contains(&format!("ALERT: profile {name} needs sign-in")))?;
    [400u16, 401]
        .into_iter()
        .find(|code| line.contains(&format!("refresh rejected (http {code})")))
}

fn assert_no_token_text(e: &Env) {
    let log = log_of(e);
    for token in [OLD_ACCESS, OLD_REFRESH, NEW_ACCESS, NEW_REFRESH] {
        assert!(!log.contains(token), "a token reached the rotate log");
    }
}

#[test]
fn an_expired_login_with_a_working_refresh_token_is_renewed_once_and_measured() {
    let (e, ctx) = setup(200, true);
    let dir = e.root.join("spare");
    let snap = first_snapshot(&e, &ctx);
    assert!(snap.candidates.contains(&n("spare")), "{:?}", snap.skips);
    assert!(snap.measured_account(&n("spare")).is_some());
    assert_eq!(skip_of(&snap, "spare"), None);
    assert_eq!(
        posts(),
        [(dir.clone(), true)],
        "one refresh, under the lock"
    );
    assert_eq!(reads_of(&dir), 1, "one identity read after the refresh");
    assert!(!dir.join(".oauth_refresh.lock").exists());
    let saved = json(&e.slot("spare"));
    assert!(saved["claudeAiOauth"]["expiresAt"].as_i64().unwrap() > now() * 1000);
    // A second snapshot of the same cycle, as revalidation takes, reads the
    // renewed login and sends nothing.
    let again = first_snapshot(&e, &ctx);
    assert!(again.candidates.contains(&n("spare")));
    assert_eq!(posts().len(), 1);
}

#[test]
fn a_refresh_the_server_refuses_needs_sign_in_with_one_alert_per_cycle() {
    let (e, mut ctx) = setup(400, true);
    let before = std::fs::read(e.slot("spare")).unwrap();
    let snap = first_snapshot(&e, &ctx);
    assert_eq!(skip_of(&snap, "spare"), Some(Skip::NeedsSignIn));
    assert!(
        snap.candidate_refusals
            .contains(&(n("spare"), reason::REFRESH_REJECTED))
    );
    assert_eq!(
        reads_of(&e.root.join("spare")),
        0,
        "no identity read after a refusal"
    );
    assert_eq!(
        std::fs::read(e.slot("spare")).unwrap(),
        before,
        "the login is unchanged"
    );
    ctx.identity_budget.reset();
    run_cycle(&mut ctx, Mode::Watch).unwrap();
    assert_eq!(alerts_for(&e, "spare"), 1);
    assert_eq!(
        alert_status(&e, "spare"),
        Some(400),
        "the alert gives the answer"
    );
    assert_eq!(posts().len(), 2, "one refresh in the cycle");
    // Each cycle tries the rejected login once more, and only once.
    run_cycle(&mut ctx, Mode::Watch).unwrap();
    assert_eq!(alerts_for(&e, "spare"), 2, "one alert in each cycle");
    assert_eq!(posts().len(), 3, "one refresh in each cycle");
    assert_no_token_text(&e);
}

#[test]
fn an_expired_login_with_no_refresh_token_needs_sign_in_and_sends_nothing() {
    let (e, mut ctx) = setup(200, false);
    let snap = first_snapshot(&e, &ctx);
    assert_eq!(skip_of(&snap, "spare"), Some(Skip::NeedsSignIn));
    assert!(
        snap.candidate_refusals
            .contains(&(n("spare"), reason::NO_REFRESH_TOKEN))
    );
    assert!(posts().is_empty(), "no request is sent");
    ctx.identity_budget.reset();
    run_cycle(&mut ctx, Mode::Watch).unwrap();
    assert_eq!(alerts_for(&e, "spare"), 1);
    assert!(posts().is_empty());
    assert_no_token_text(&e);
}

#[test]
fn a_login_past_its_time_limit_needs_sign_in_with_one_alert() {
    // A token server may answer the refresh of a login past its time limit
    // with 401 as well as with 400; either is a rejection.
    let (e, mut ctx) = setup(401, true);
    run_cycle(&mut ctx, Mode::Watch).unwrap();
    assert_eq!(posts().len(), 1, "one refresh in the cycle");
    assert_eq!(alerts_for(&e, "spare"), 1);
    assert_eq!(
        alert_status(&e, "spare"),
        Some(401),
        "the alert gives the answer"
    );
    ctx.identity_budget.reset();
    let snap = first_snapshot(&e, &ctx);
    assert_eq!(skip_of(&snap, "spare"), Some(Skip::NeedsSignIn));
    assert!(
        snap.candidate_refusals
            .contains(&(n("spare"), reason::REFRESH_UNAUTHORIZED))
    );
    assert!(
        !snap.unmeasured_plan().contains(&n("spare")),
        "it holds no move"
    );
    assert_no_token_text(&e);
}

#[test]
fn the_summary_counts_needs_sign_in_apart_from_unknown() {
    let (e, ctx) = setup(400, true);
    for (name, uuid) in [("plain", "u-plain"), ("odd", "u-odd")] {
        e.store.add(&n(name)).unwrap();
        let dir = e.root.join(name);
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        private(
            &dir.join(".claude.json"),
            &json!({"oauthAccount": {"accountUuid": uuid, "emailAddress": format!("{name}@example.com")}})
                .to_string(),
        );
        login(&dir.join(CREDS));
    }
    // `odd`'s identity cannot be read: unknown, not needs sign-in.
    let mut doc = json(&e.slot("odd"));
    doc.as_object_mut().unwrap().remove("task1753FakeIdentity");
    private(&e.slot("odd"), &doc.to_string());
    let snap = first_snapshot(&e, &ctx);
    assert_eq!(skip_of(&snap, "spare"), Some(Skip::NeedsSignIn));
    assert_eq!(skip_of(&snap, "odd"), Some(Skip::NoAccount));
    assert!(snap.candidates.contains(&n("plain")));
    let probes = vec![(n("plain"), rd(10.0, 10.0, None))];
    let seen = build(
        &snap,
        Extra::default(),
        &probes,
        &BTreeMap::new(),
        95,
        now(),
    );
    let count = |want: fn(&Basis) -> bool| seen.logins.values().filter(|s| want(&s.basis)).count();
    assert_eq!(count(|b| *b == Basis::NeedsSignIn), 1);
    assert_eq!(count(|b| *b == Basis::IdentityUnavailable), 1);
    assert_eq!(count(|b| *b == Basis::Probe), 1);
    // The summary line's own counting (`target_msg::counts` renders this).
    let t = tally(&seen);
    assert_eq!(t.sign_in, 1, "needs sign-in has its own count");
    assert_eq!(
        t.unknown.get(&ProbeLabel::IdentityUnavailable),
        Some(&1),
        "only the unreadable identity is unknown"
    );
    assert_eq!(t.unknown.values().sum::<usize>(), 1);
    assert_eq!(t.failed, 0, "needs sign-in is not counted as failed");
    assert!(t.not_read.is_empty());
    assert!(!snap.unmeasured_plan().contains(&n("spare")));
    assert!(snap.unmeasured_plan().contains(&n("odd")));
}

/// `profile switch` takes the same locked prelude as a rotate cycle, with a
/// context that is not read-only, so an expired candidate login is renewed
/// there too: once, under its lock, before its identity is read.
#[test]
fn a_manual_switch_renews_an_expired_candidate_login_the_same_way() {
    let (e, ctx) = setup(200, true);
    let dir = e.root.join("spare");
    let _ = switch_in(ctx, &n("spare"));
    assert_eq!(
        posts(),
        [(dir.clone(), true)],
        "one refresh, under the lock"
    );
    assert!(
        reads_of(&dir) >= 1,
        "the identity is read after the refresh"
    );
    assert!(!dir.join(".oauth_refresh.lock").exists());
}

/// A switch whose candidate's refresh the server rejects sends that one
/// refresh, alerts on the login and does not move onto it.
#[test]
fn a_manual_switch_onto_a_login_that_needs_sign_in_does_not_move() {
    let (e, ctx) = setup(400, true);
    let before = std::fs::read(e.slot("spare")).unwrap();
    let result = switch_in(ctx, &n("spare"));
    assert!(
        !matches!(result, Ok(Ok(Switched::Moved { .. }))),
        "{result:?}"
    );
    assert_eq!(posts().len(), 1, "one refresh in the switch");
    assert_eq!(reads_of(&e.root.join("spare")), 0);
    assert_eq!(std::fs::read(e.slot("spare")).unwrap(), before);
    assert_no_token_text(&e);
}

#[path = "tests_issue_2378_budget.rs"]
mod budget;
