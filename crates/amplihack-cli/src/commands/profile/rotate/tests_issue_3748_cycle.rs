//! Issue #3748: why a login stops being signed in.
//!
//! A refresh the token server refuses keeps the answer's `error` value, and
//! only that, in the needs-sign-in alert with the status and the time of the
//! refusal. A login file that loses its OAuth tokens between two cycles,
//! with no amplihack step writing it, gives one ALERT.
//!
//! The refresh is the real `usage_direct::refresh_expired_noted`, answered by
//! a stand-in token server (`FakeHttp::scripted`) on a stand-in clock. Every
//! login lives in a temporary profile root and a private HOME under the
//! process TMPDIR, and nothing reaches a real endpoint.

use crate::commands::profile::rotate::cycle::{Ctx, CycleOutcome, Mode, run_cycle};
use crate::commands::profile::rotate::log::{RotateLog, Sink, msg};
use crate::commands::profile::rotate::login_files::{
    LoginFile, LoginFiles, MAX_LOGIN_FILES, changed_outside, check,
};
use crate::commands::profile::rotate::observe::{Measurement, Snap, decide_measured};
use crate::commands::profile::rotate::tests::tests_fixture_identity;
use crate::commands::profile::rotate::tests_issue_1870::rd;
use crate::commands::profile::rotate::tests_revalidate_cause::{ctx_with, log_of, probes_for};
use crate::commands::profile::rotate::tests_swap::{CREDS, Env, env, json, login, n, private};
use crate::commands::profile::tests_fake_http::{FakeHttp, Reply};
use crate::commands::profile::usage_direct::{self, Endpoints, Refused, Request};
use crate::test_support::virtual_clock::VirtualClock;
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::ffi::OsStr;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::time::{Duration, SystemTime};

static NO_CANCEL: AtomicBool = AtomicBool::new(false);
/// The modification time given to a login rewritten outside amplihack.
const CHANGED_AT: i64 = 1_760_000_123;

thread_local! {
    static NOW: Cell<i64> = const { Cell::new(0) };
    /// The status and body the stand-in token server answers with.
    static ANSWER: RefCell<(u16, Value)> = const { RefCell::new((200, Value::Null)) };
}

fn now() -> i64 {
    NOW.with(Cell::get)
}

/// The rotator's refresh, with the stand-in server and clock in place of
/// the environment's endpoints and the system clock.
fn stand_in_refresh(root: &Path, dir: &Path) -> Result<bool, Refused> {
    let (status, body) = ANSWER.with(|a| a.borrow().clone());
    let fake = FakeHttp::scripted(move |_, _| match status {
        200 => Reply::json(
            200,
            &json!({"access_token": "FAKE-ACCESS-3748-new", "expires_in": 28_800}),
        ),
        code => Reply::json(code, &body),
    });
    let (ep, _) = Endpoints::resolve(
        Some(OsStr::new(&fake.base())),
        Some(OsStr::new(&fake.token_url())),
    );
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
    usage_direct::refresh_expired_noted(&ep, &req, &ctx)
}

fn measure(ctx: &Ctx, snap: &Snap) -> Result<Measurement, crate::commands::profile::ProfileError> {
    let probes = probes_for(snap, &[("spare", rd(10.0, 10.0, None))]);
    decide_measured(ctx, snap, rd(10.0, 10.0, None), probes, (ctx.now)())
}

/// The fixture and its rotator context; the stand-in server answers a
/// refresh with `status` and `body`.
fn setup(status: u16, body: Value) -> (Env, Ctx) {
    NOW.with(|c| c.set(chrono::Utc::now().timestamp()));
    ANSWER.with(|a| *a.borrow_mut() = (status, body));
    let e = env();
    let mut ctx = ctx_with(&e, measure);
    ctx.pause = |_| {};
    ctx.now = now;
    ctx.identity = tests_fixture_identity::read;
    ctx.refresh = stand_in_refresh;
    (e, ctx)
}

/// Gives `spare` an access token that expired an hour ago and a refresh
/// token, so the cycle renews it before reading its identity.
fn expire_spare(e: &Env) {
    let path = e.slot("spare");
    let mut doc = json(&path);
    let oauth = doc["claudeAiOauth"].as_object_mut().unwrap();
    oauth.insert("accessToken".into(), "FAKE-ACCESS-3748-old".into());
    oauth.insert("refreshToken".into(), "FAKE-REFRESH-3748-old".into());
    oauth.insert("expiresAt".into(), ((now() - 3600) * 1000).into());
    private(&path, &doc.to_string());
}

/// Gives the live login in `~/.claude`, `work`'s, an access token that
/// expired an hour ago and a refresh token.
fn expire_live(e: &Env) {
    let path = e.live();
    let mut doc = json(&path);
    let oauth = doc["claudeAiOauth"].as_object_mut().unwrap();
    oauth.insert("accessToken".into(), "FAKE-ACCESS-3748-live".into());
    oauth.insert("refreshToken".into(), "FAKE-REFRESH-3748-live".into());
    oauth.insert("expiresAt".into(), ((now() - 3600) * 1000).into());
    private(&path, &doc.to_string());
}

/// Adds a plan profile `gone` with an OAuth fixture login.
fn add_gone(e: &Env) {
    e.store.add(&n("gone")).unwrap();
    let dir = e.root.join("gone");
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    private(
        &dir.join(".claude.json"),
        &json!({"oauthAccount": {"accountUuid": "u-gone", "emailAddress": "gone@example.com"}})
            .to_string(),
    );
    login(&dir.join(CREDS));
}

/// Rewrites `gone`'s login as a file with no OAuth tokens, as a tool other
/// than amplihack might, and dates it [`CHANGED_AT`].
fn strip_gone(e: &Env) {
    let path = e.slot("gone");
    private(&path, "{}");
    let at = SystemTime::UNIX_EPOCH + Duration::from_secs(CHANGED_AT as u64);
    let file = std::fs::File::options().write(true).open(&path).unwrap();
    file.set_modified(at).unwrap();
}

fn sign_in_alert(e: &Env, name: &str) -> String {
    log_of(e)
        .lines()
        .find(|l| l.contains(&format!("ALERT: profile {name} needs sign-in")))
        .unwrap_or_else(|| panic!("no needs-sign-in alert for {name}:\n{}", log_of(e)))
        .to_string()
}

fn changed_alerts(e: &Env) -> Vec<String> {
    log_of(e)
        .lines()
        .filter(|l| l.contains("login changed outside amplihack"))
        .map(str::to_string)
        .collect()
}

/// The `refused at` part of `line`, parsed as RFC 3339 in UTC.
fn refused_at(line: &str) -> chrono::DateTime<chrono::FixedOffset> {
    let at = line
        .split("; ")
        .find_map(|part| part.strip_prefix("refused at "))
        .expect("a refused at part");
    assert!(at.ends_with('Z'), "UTC with Z: {at}");
    chrono::DateTime::parse_from_rfc3339(at).unwrap()
}

#[test]
fn a_refused_refresh_gives_the_error_value_the_status_and_the_time() {
    let (e, mut ctx) = setup(400, json!({"error": "invalid_grant"}));
    expire_spare(&e);
    let before = chrono::Utc::now().timestamp();
    run_cycle(&mut ctx, Mode::Watch).unwrap();
    let line = sign_in_alert(&e, "spare");
    assert!(line.contains("refresh rejected (http 400)"), "{line}");
    assert!(line.contains("; error invalid_grant;"), "{line}");
    // The time is the refresh's own clock: the stand-in starts it at now().
    assert_eq!(refused_at(&line).timestamp(), now(), "{line}");
    assert!(now() >= before, "{line}");
    let parts: Vec<_> = line.split("; ").collect();
    let at = parts.iter().position(|p| p.starts_with("refused at "));
    let expiry = parts.iter().position(|p| p.starts_with("expiresAt "));
    assert!(at < expiry, "the refusal comes before the expiry: {line}");
}

#[test]
fn a_refused_refresh_of_the_live_login_names_the_profile_and_the_refusal() {
    let (e, mut ctx) = setup(400, json!({"error": "invalid_grant"}));
    expire_live(&e);
    run_cycle(&mut ctx, Mode::Watch).unwrap();
    let log = log_of(&e);
    let line = log
        .lines()
        .find(|l| l.contains(msg::LIVE_REFRESH_FAILED))
        .unwrap_or_else(|| panic!("no live refresh line:\n{log}"));
    let tail = format!(
        "{} (refresh rejected (http 400)); profile work; error invalid_grant; refused at ",
        msg::LIVE_REFRESH_FAILED
    );
    assert!(line.contains(&tail), "{line}");
    assert_eq!(refused_at(line).timestamp(), now(), "{line}");
    for value in ["FAKE-ACCESS-3748", "FAKE-REFRESH-3748"] {
        assert!(!log.contains(value), "{value} was written");
    }
}

#[test]
fn a_record_that_cannot_be_saved_is_logged_and_its_alert_comes_again() {
    use std::os::unix::fs::PermissionsExt as _;
    let (e, mut ctx) = setup(200, Value::Null);
    add_gone(&e);
    run_cycle(&mut ctx, Mode::Watch).unwrap();
    assert!(e.rs.load_ledger().unwrap().unwrap().login_files["gone"].oauth);
    strip_gone(&e);
    // A rotate state folder the owner cannot write refuses the save; the
    // ledger is still read and the open log still appended to.
    let mode = |m| std::fs::set_permissions(&e.rs.dir, std::fs::Permissions::from_mode(m)).unwrap();
    let mut out = Sink::new(RotateLog::open(&e.rs.log, &e.rs.log1).ok(), false, false);
    mode(0o500);
    check(&ctx, &mut out);
    check(&ctx, &mut out);
    mode(0o700);
    // The record still holds the OAuth login, so the ALERT came twice.
    assert_eq!(changed_alerts(&e).len(), 2, "{}", log_of(&e));
    let log = log_of(&e);
    let refused = log
        .lines()
        .filter(|l| {
            l.contains("skip: login file record not saved; a login-changed ALERT may repeat (")
        })
        .count();
    assert_eq!(refused, 2, "{log}");
    assert!(e.rs.load_ledger().unwrap().unwrap().login_files["gone"].oauth);
    // Once a save succeeds the record is up to date and the ALERT stops.
    check(&ctx, &mut out);
    check(&ctx, &mut out);
    assert_eq!(changed_alerts(&e).len(), 3, "{}", log_of(&e));
    assert!(!e.rs.load_ledger().unwrap().unwrap().login_files["gone"].oauth);
}

#[test]
fn nothing_of_the_answer_but_its_error_value_reaches_the_log() {
    let secret = format!("sk-ant-ort01-{}", "Q7x".repeat(40));
    let long_error = format!(
        "  \u{1}inv\"alid\\_\u{7f}gr\nant{}SECRET-ERROR-TAIL",
        "y".repeat(80)
    );
    let body = json!({
        "error": long_error,
        "error_description": "SECRET-DESCRIPTION-3748",
        "error_uri": "https://example.invalid/SECRET-URI-3748",
        "access_token": secret,
        "refresh_token": "SECRET-REFRESH-3748",
    });
    let (e, mut ctx) = setup(401, body);
    expire_spare(&e);
    run_cycle(&mut ctx, Mode::Watch).unwrap();
    let kept: String = format!("invalid_grant{}", "y".repeat(80))
        .chars()
        .take(64)
        .collect();
    let line = sign_in_alert(&e, "spare");
    assert!(line.contains("refresh rejected (http 401)"), "{line}");
    assert!(line.contains(&format!("; error {kept};")), "{line}");
    let ledger = std::fs::read_to_string(&e.rs.ledger).unwrap_or_default();
    for text in [log_of(&e), ledger] {
        for value in [
            secret.as_str(),
            "SECRET",
            "FAKE-ACCESS-3748",
            "FAKE-REFRESH-3748",
        ] {
            assert!(!text.contains(value), "{value} was written");
        }
    }
}

#[test]
fn a_login_that_loses_its_oauth_tokens_between_cycles_gives_one_alert() {
    let (e, mut ctx) = setup(200, Value::Null);
    add_gone(&e);
    let size_before = std::fs::metadata(e.slot("gone")).unwrap().len();
    run_cycle(&mut ctx, Mode::Watch).unwrap();
    assert!(changed_alerts(&e).is_empty());
    strip_gone(&e);
    for _ in 0..3 {
        ctx.identity_budget.reset();
        run_cycle(&mut ctx, Mode::Watch).unwrap();
    }
    let alerts = changed_alerts(&e);
    assert_eq!(alerts.len(), 1, "{alerts:#?}");
    let line = &alerts[0];
    let changed = chrono::DateTime::from_timestamp(CHANGED_AT, 0)
        .unwrap()
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    assert!(line.contains("ALERT: profile gone "), "{line}");
    assert!(line.contains(&format!("changed {changed}")), "{line}");
    assert!(
        line.contains(&format!("size {size_before} -> 2 bytes")),
        "{line}"
    );
    assert!(line.contains("amplihack profile login gone"), "{line}");
    assert!(!log_of(&e).contains("SENTINEL"), "no token is logged");
}

#[test]
fn a_login_rewritten_while_amplihack_swapped_gives_no_alert() {
    let (e, mut ctx) = setup(200, Value::Null);
    add_gone(&e);
    run_cycle(&mut ctx, Mode::Watch).unwrap();
    strip_gone(&e);
    // An amplihack swap between the cycles moves logins and records its time.
    let mut l = e.rs.load_ledger().unwrap().unwrap();
    l.swapped_at = Some(l.swapped_at.unwrap_or(0) + 60);
    e.rs.save_ledger(&l).unwrap();
    for _ in 0..2 {
        ctx.identity_budget.reset();
        run_cycle(&mut ctx, Mode::Watch).unwrap();
    }
    assert!(changed_alerts(&e).is_empty(), "{}", log_of(&e));
    let record = e.rs.load_ledger().unwrap().unwrap().login_files;
    assert!(!record["gone"].oauth, "the record is refreshed");
}

#[test]
fn the_cycles_own_refresh_gives_no_alert() {
    let (e, mut ctx) = setup(200, Value::Null);
    expire_spare(&e);
    for _ in 0..3 {
        ctx.identity_budget.reset();
        run_cycle(&mut ctx, Mode::Watch).unwrap();
    }
    assert!(changed_alerts(&e).is_empty(), "{}", log_of(&e));
    let saved = json(&e.slot("spare"));
    assert!(saved["claudeAiOauth"]["expiresAt"].as_i64().unwrap() > now() * 1000);
    let record = e.rs.load_ledger().unwrap().unwrap().login_files;
    assert!(record["spare"].oauth);
}

/// `work`, the live login, is spent and `spare` has room, so the cycle swaps.
fn measure_spent(
    ctx: &Ctx,
    snap: &Snap,
) -> Result<Measurement, crate::commands::profile::ProfileError> {
    let probes = probes_for(snap, &[("spare", rd(10.0, 10.0, None))]);
    decide_measured(ctx, snap, rd(95.0, 35.0, None), probes, (ctx.now)())
}

fn dropped_lines(e: &Env) -> usize {
    log_of(e)
        .lines()
        .filter(|l| l.contains("skip: login file record: dropped "))
        .count()
}

#[test]
fn a_damaged_login_files_entry_still_lets_the_cycle_choose_and_swap() {
    let (e, mut ctx) = setup(200, Value::Null);
    ctx.measure = Some(measure_spent);
    let mut doc = json(&e.rs.ledger);
    let good = json!({"oauth": true, "size": 300, "mtime": CHANGED_AT, "live": true});
    doc["login_files"] = json!({
        "work": good,
        "spare": {"oauth": "yes", "size": -1},
        "../escape": good,
    });
    private(&e.rs.ledger, &doc.to_string());
    let loaded = e.rs.load_ledger().unwrap().unwrap();
    assert_eq!(loaded.login_files.keys().collect::<Vec<_>>(), ["work"]);

    assert_eq!(
        run_cycle(&mut ctx, Mode::Watch).unwrap(),
        CycleOutcome::Swapped
    );
    let ledger = e.rs.load_ledger().unwrap().unwrap();
    assert_eq!(ledger.live.as_deref(), Some("spare"), "{}", log_of(&e));
    assert_eq!(dropped_lines(&e), 1, "{}", log_of(&e));
    let line = log_of(&e)
        .lines()
        .find(|l| l.contains("skip: login file record: dropped "))
        .map(str::to_string)
        .unwrap();
    assert!(line.contains("dropped 2 "), "{line}");
    assert!(
        !line.contains("escape"),
        "an invalid name is not shown: {line}"
    );
    // The damaged entries are gone from the file, so the line is not repeated.
    let stored = json(&e.rs.ledger)["login_files"].clone();
    assert!(stored.get("../escape").is_none(), "{stored}");
    assert!(stored["spare"]["oauth"].is_boolean(), "{stored}");
    let mut out = Sink::new(RotateLog::open(&e.rs.log, &e.rs.log1).ok(), false, false);
    check(&ctx, &mut out);
    assert_eq!(dropped_lines(&e), 1, "{}", log_of(&e));
}

#[test]
fn a_first_cycle_with_no_record_gives_no_alert() {
    let (e, mut ctx) = setup(200, Value::Null);
    add_gone(&e);
    strip_gone(&e);
    assert!(e.rs.load_ledger().unwrap().unwrap().login_files.is_empty());
    run_cycle(&mut ctx, Mode::Watch).unwrap();
    ctx.identity_budget.reset();
    run_cycle(&mut ctx, Mode::Watch).unwrap();
    assert!(changed_alerts(&e).is_empty(), "{}", log_of(&e));
}

fn file(oauth: bool, live: bool, swapped_at: Option<i64>) -> LoginFile {
    LoginFile {
        oauth,
        size: if oauth { 300 } else { 2 },
        mtime: CHANGED_AT,
        live,
        swapped_at,
    }
}

fn one(f: LoginFile) -> LoginFiles {
    LoginFiles::from([("p".to_string(), f)])
}

#[test]
fn only_a_loss_in_the_same_place_with_no_swap_counts() {
    let held = one(file(true, false, Some(5)));
    let count = |now: LoginFiles, swapped: Option<i64>, journal: bool| {
        changed_outside(&held, &now, swapped, journal).count()
    };
    assert_eq!(count(one(file(false, false, Some(5))), Some(5), false), 1);
    assert_eq!(count(one(file(true, false, Some(5))), Some(5), false), 0);
    assert_eq!(count(one(file(false, true, Some(5))), Some(5), false), 0);
    assert_eq!(count(one(file(false, false, Some(6))), Some(6), false), 0);
    assert_eq!(count(one(file(false, false, Some(5))), Some(5), true), 0);
    assert_eq!(count(LoginFiles::new(), Some(5), false), 0);
    let none = LoginFiles::new();
    let now = one(file(false, false, Some(5)));
    assert_eq!(changed_outside(&none, &now, Some(5), false).count(), 0);
}

fn kept(body: &str) -> Option<String> {
    usage_direct::refusal_error(body.as_bytes())
}

#[test]
fn the_error_value_is_kept_only_when_it_is_a_usable_string() {
    assert_eq!(
        kept(r#"{"error":"invalid_grant"}"#).as_deref(),
        Some("invalid_grant")
    );
    assert_eq!(kept(r#"{"error_description":"x"}"#), None, "absent");
    assert_eq!(kept(r#"{"error":42}"#), None, "not a string");
    assert_eq!(kept(r#"{"error":{"code":"invalid_grant"}}"#), None);
    assert_eq!(kept(r#"{"error":null}"#), None);
    assert_eq!(kept(r#"{"error":""}"#), None, "empty");
    assert_eq!(kept(r#"{"error":"  \n\t "}"#), None, "nothing printable");
    assert_eq!(kept(r#"["invalid_grant"]"#), None, "not an object");
    assert_eq!(kept("invalid_grant"), None, "not JSON");
    assert_eq!(kept(""), None);
}

#[test]
fn the_error_value_keeps_printable_ascii_and_at_most_64_characters() {
    let long = "z".repeat(100);
    let value = kept(&json!({ "error": long }).to_string()).unwrap();
    assert_eq!(value, "z".repeat(64));
    let odd = json!({"error": " in\u{0}va\"lid\\\u{1b}[31m_gr\u{202e}ant\u{e9} "}).to_string();
    assert_eq!(kept(&odd).as_deref(), Some("invalid[31m_grant"));
    let both =
        json!({"error": "invalid_grant", "error_description": "SECRET", "access_token": "SECRET"});
    assert_eq!(kept(&both.to_string()).as_deref(), Some("invalid_grant"));
}

#[test]
fn profiles_past_the_record_cap_give_one_line_per_cycle_with_their_count() {
    let (e, mut ctx) = setup(200, Value::Null);
    // `work` and `spare` plus these make two more than the record holds.
    for i in 0..MAX_LOGIN_FILES {
        let name = format!("extra{i:02}");
        e.store.add(&n(&name)).unwrap();
        login(&e.root.join(&name).join(CREDS));
    }
    for _ in 0..2 {
        ctx.identity_budget.reset();
        run_cycle(&mut ctx, Mode::Watch).unwrap();
    }
    let lines: Vec<_> = log_of(&e)
        .lines()
        .filter(|l| l.contains("skip: login file record: "))
        .map(str::to_string)
        .collect();
    assert_eq!(lines.len(), 2, "one line per cycle: {lines:#?}");
    assert!(
        lines.iter().all(|l| l.contains(": 2 profiles left out;")),
        "{lines:#?}"
    );
    let record = e.rs.load_ledger().unwrap().unwrap().login_files;
    assert_eq!(record.len(), MAX_LOGIN_FILES);
}
