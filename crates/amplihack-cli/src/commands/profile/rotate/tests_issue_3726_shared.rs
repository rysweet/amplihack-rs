//! Issue #3726: every caller that reads a login's usage shares one reading
//! of it. The last answer of the usage endpoint is kept per login with the
//! time of its request, and a later caller within the age bound
//! (`passive_max_age`) is served it in place of a request. A reader with a
//! bound of 0, as both rotator re-reads use, always sends its request, and
//! its answer becomes the shared reading. A failed read, a new sign-in and a
//! reading past the bound are never served, a read the endpoint refuses drops
//! the kept reading, and a served reading is not recorded again.
//!
//! Every test uses a private profile root and home in a temporary folder and
//! a loopback stand-in for the usage endpoint with a fake token. No process
//! environment is set.

use super::cycle::Ctx;
use super::decide::Probed;
use super::fresh;
use super::measure;
use super::{TuneFlags, settings};
use crate::commands::profile::auto_switch::kit::State;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::probe_limits::ProbeMode;
use crate::commands::profile::store::ProfileStore;
use crate::commands::profile::tests_fake_http::{FakeHttp, Reply};
use crate::commands::profile::usage_cmd::{ENV_CREDENTIAL_VARS, Probe, RowReader};
use crate::commands::profile::usage_direct::USAGE_PATH;
use crate::commands::profile::usage_source::{ClaudeGate, LazyBinary, Source, SourceEnv};
use crate::test_support::{EnvGuard, env_lock};
use serde_json::{Value, json};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::time::Duration;

const NAME: &str = "spare";

struct Setup {
    _tmp: tempfile::TempDir,
    ctx: Ctx,
    state: State,
    fake: FakeHttp,
    /// The HTTP status the stand-in gives next; 200 answers with a body.
    status: Arc<AtomicU16>,
    /// Whether the stand-in's answer has usage credits on.
    credits: Arc<AtomicBool>,
}

fn iso(t: i64) -> String {
    chrono::DateTime::from_timestamp(t, 0)
        .unwrap()
        .format("%Y-%m-%dT%H:%M:%SZ")
        .to_string()
}

/// A usage body whose session figure is the request's position (1, 2, ...),
/// so a test can tell which request a reading came from.
fn body(nth: usize, credits: bool) -> Value {
    let now = chrono::Utc::now().timestamp();
    json!({
        "five_hour": {"utilization": nth as f64, "resets_at": iso(now + 3600)},
        "seven_day": {"utilization": 20.0, "resets_at": iso(now + 3 * 86_400)},
        "extra_usage": {"is_enabled": credits}
    })
}

fn write_token(dir: &std::path::Path, token: &str) {
    let creds = super::super::tests_issue_1886::creds_doc(token, 3_600_000);
    amplihack_utils::secure_files::write_private_atomic(dir, ".credentials.json", creds.as_bytes())
        .unwrap();
}

fn setup() -> Setup {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("profiles");
    let home = tmp.path().join("home");
    let dir = root.join(NAME);
    for p in [&root, &dir, &home] {
        fs::create_dir_all(p).unwrap();
        fs::set_permissions(p, fs::Permissions::from_mode(0o700)).unwrap();
    }
    write_token(&dir, &super::super::tests_issue_1886::fake_token());
    let state = State::new(&root).unwrap();
    state.ensure().unwrap();
    let settings = settings::resolve(&TuneFlags::default(), None, &|_| None).unwrap();
    let ctx = Ctx::new(ProfileStore::new(root), home, settings);
    let status = Arc::new(AtomicU16::new(200));
    let next = Arc::clone(&status);
    let credits = Arc::new(AtomicBool::new(false));
    let on = Arc::clone(&credits);
    let fake = FakeHttp::start(move |seen, n| {
        if seen.method == "GET" && seen.path == USAGE_PATH {
            match next.load(Ordering::SeqCst) {
                200 => Reply::json(200, &body(n + 1, on.load(Ordering::SeqCst))),
                429 => Reply::json(429, &json!({})).header("Retry-After", "600"),
                code => Reply::json(code, &json!({})),
            }
        } else {
            Reply::json(404, &json!({}))
        }
    });
    Setup {
        _tmp: tmp,
        ctx,
        state,
        fake,
        status,
        credits,
    }
}

/// `direct` mode, so a failed request is an error row and never starts
/// `claude`.
fn env(fake: &FakeHttp, passive_max_age: u64) -> SourceEnv {
    SourceEnv {
        mode: ProbeMode::Direct,
        passive_max_age,
        spend_probe: false,
        kept: true,
        endpoints: super::super::tests_issue_1886::endpoints(fake),
        timeout: Duration::from_secs(5),
    }
}

/// A reader set up as `profile usage` sets one up: it records nothing itself.
fn usage_command_reader(s: &Setup, passive_max_age: u64) -> RowReader {
    RowReader {
        store: s.ctx.store.clone(),
        env: env(&s.fake, passive_max_age),
        binary: LazyBinary::claude(),
        gate: ClaudeGate::new(1),
        home: Some(s.ctx.home.clone()),
        no_refresh: None,
        overflow: Vec::new(),
        excluded: Some(Vec::new()),
        once: None,
        now: chrono::Utc::now().timestamp(),
        clock: || chrono::Utc::now().timestamp(),
        keep_raw: false,
        record_usage: false,
        live_unstored: false,
        model_weeks: None,
    }
}

/// A rotator reader, as a cycle builds one: it records its own readings.
fn rotator_reader(s: &Setup, passive_max_age: u64) -> RowReader {
    let now = chrono::Utc::now().timestamp();
    let reader = measure::reader(&s.ctx, env(&s.fake, passive_max_age), 1, now);
    assert!(reader.record_usage);
    reader
}

fn read(reader: &RowReader) -> Probe {
    let name = ProfileName::parse(NAME).unwrap();
    reader.profile_with(&name, false, |_| panic!("no claude in this test"))
}

/// Issue #3392: a read of the live login's row, whose token is in the home's
/// `.claude` folder.
fn read_live(reader: &RowReader) -> Probe {
    let name = ProfileName::parse(NAME).unwrap();
    reader.profile_with(&name, true, |_| panic!("no claude in this test"))
}

fn requests(s: &Setup) -> usize {
    s.fake.count("GET", USAGE_PATH)
}

fn session(p: &Probe) -> Option<f64> {
    p.report.session.as_ref().map(|w| w.used_percentage)
}

/// The login's kept reading on disk: the only `.usage` record.
fn record(s: &Setup) -> PathBuf {
    let dir = s.ctx.home.join(".usage-retry");
    let mut found: Vec<PathBuf> = fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "usage"))
        .collect();
    assert_eq!(found.len(), 1, "{found:?}");
    found.remove(0)
}

/// Moves the kept reading's request time back by `secs`, and gives the new
/// time.
fn age_record(s: &Setup, secs: i64) -> i64 {
    let path = record(s);
    let mut doc: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let at = doc["report"]["observed_at"].as_i64().unwrap() - secs;
    doc["report"]["observed_at"] = json!(at);
    let name = path.file_name().unwrap().to_str().unwrap();
    amplihack_utils::secure_files::write_private_atomic(
        path.parent().unwrap(),
        name,
        doc.to_string().as_bytes(),
    )
    .unwrap();
    at
}

#[test]
fn issue_3726_a_usage_command_read_and_a_rotator_read_share_one_request() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let _env = EnvGuard::unset(ENV_CREDENTIAL_VARS);
    let s = setup();
    let first = read(&usage_command_reader(&s, 300));
    assert_eq!(first.source, Some(Source::Direct));
    assert!(first.error.is_none(), "{:?}", first.error);

    let second = read(&rotator_reader(&s, 300));
    assert_eq!(second.source, Some(Source::Cached));
    assert!(second.error.is_none(), "{:?}", second.error);
    assert_eq!(session(&second), session(&first));
    assert_eq!(requests(&s), 1);
}

#[test]
fn issue_3726_a_reading_past_the_bound_is_read_again() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let _env = EnvGuard::unset(ENV_CREDENTIAL_VARS);
    let s = setup();
    read(&usage_command_reader(&s, 300));
    let within = read(&usage_command_reader(&s, 300));
    assert_eq!(within.source, Some(Source::Cached));
    assert_eq!(requests(&s), 1);

    age_record(&s, 301);
    let past = read(&usage_command_reader(&s, 300));
    assert_eq!(past.source, Some(Source::Direct));
    assert_eq!(session(&past), Some(2.0));
    assert_eq!(requests(&s), 2);
}

#[test]
fn issue_3726_a_fresh_reader_always_requests_and_its_answer_is_shared() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let _env = EnvGuard::unset(ENV_CREDENTIAL_VARS);
    let s = setup();
    read(&usage_command_reader(&s, 300));
    let cached = read(&usage_command_reader(&s, 300));
    assert_eq!(cached.source, Some(Source::Cached));
    assert_eq!(requests(&s), 1);

    // A bound of 0, as `reread_env` sets for both rotator re-reads: the
    // request is sent although a reading within the bound is kept.
    let fresh = read(&usage_command_reader(&s, 0));
    assert_eq!(fresh.source, Some(Source::Direct));
    assert_eq!(session(&fresh), Some(2.0));
    assert_eq!(requests(&s), 2);

    let later = read(&usage_command_reader(&s, 300));
    assert_eq!(later.source, Some(Source::Cached));
    assert_eq!(session(&later), Some(2.0));
    assert_eq!(requests(&s), 2);

    // A rotator reader with the same bound sends its request too.
    let rotator = read(&rotator_reader(&s, 0));
    assert_eq!(rotator.source, Some(Source::Direct));
    assert_eq!(session(&rotator), Some(3.0));
    assert_eq!(requests(&s), 3);
}

#[test]
fn issue_3726_a_served_reading_keeps_its_request_time() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let _env = EnvGuard::unset(ENV_CREDENTIAL_VARS);
    let s = setup();
    read(&usage_command_reader(&s, 300));
    let requested_at = age_record(&s, 100);

    let hit = read(&rotator_reader(&s, 300));
    assert_eq!(hit.source, Some(Source::Cached));
    assert_eq!(hit.report.observed_at, Some(requested_at));
    let probed = Probed::from_report(&hit.report);
    assert_eq!(probed.observed_at, Some(requested_at));
    assert!(probed.passive);
    let measured_at = chrono::Utc::now().timestamp();
    assert_eq!(fresh::read_at(&probed, measured_at), Some(requested_at));
    assert_eq!(requests(&s), 1);
}

#[test]
fn issue_3726_a_failed_read_is_never_served() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let _env = EnvGuard::unset(ENV_CREDENTIAL_VARS);
    let s = setup();
    s.status.store(500, Ordering::SeqCst);
    let failed = read(&usage_command_reader(&s, 300));
    assert!(failed.error.is_some());
    s.status.store(200, Ordering::SeqCst);
    let next = read(&usage_command_reader(&s, 300));
    assert_eq!(next.source, Some(Source::Direct));
    assert_eq!(session(&next), Some(2.0));
    assert_eq!(requests(&s), 2);

    // A fresh read that fails for a reason that says nothing about the
    // login (here a 5xx) leaves the last good reading in place.
    s.status.store(500, Ordering::SeqCst);
    let failed = read(&usage_command_reader(&s, 0));
    assert!(failed.error.is_some());
    assert_eq!(requests(&s), 3);
    let served = read(&usage_command_reader(&s, 300));
    assert_eq!(served.source, Some(Source::Cached));
    assert!(served.error.is_none(), "{:?}", served.error);
    assert_eq!(session(&served), Some(2.0));
    assert_eq!(requests(&s), 3);
}

/// A fresh read that the usage endpoint refuses (`401` or `403`) is a
/// verdict on the login, so the reading kept for it is dropped: the next
/// caller within the bound sends its own request and gets the failure, never
/// the earlier good windows as an error-free `cached` row.
#[test]
fn issue_3726_a_refused_fresh_read_drops_the_kept_reading() {
    for refused in [401, 403] {
        let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
        let _env = EnvGuard::unset(ENV_CREDENTIAL_VARS);
        let s = setup();
        read(&usage_command_reader(&s, 300));
        let kept = read(&usage_command_reader(&s, 300));
        assert_eq!(kept.source, Some(Source::Cached));
        assert_eq!(requests(&s), 1);
        record(&s);

        s.status.store(refused, Ordering::SeqCst);
        let failed = read(&usage_command_reader(&s, 0));
        assert!(failed.error.is_some(), "{refused}");
        let sent = requests(&s);
        assert!(sent >= 2, "{refused}: {sent}");
        let left: Vec<_> = fs::read_dir(s.ctx.home.join(".usage-retry"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|x| x == "usage"))
            .collect();
        assert!(left.is_empty(), "{refused}: {left:?}");

        let next = read(&usage_command_reader(&s, 300));
        assert_ne!(next.source, Some(Source::Cached), "{refused}");
        assert!(next.error.is_some(), "{refused}");
        assert!(requests(&s) > sent, "{refused}");
    }
}

/// The verdicts that drop a kept reading, and the failures that keep it.
#[test]
fn issue_3726_only_a_verdict_on_the_login_drops_the_kept_reading() {
    use crate::commands::profile::usage_direct::{evicts_reading, reason};
    for why in [
        reason::HTTP_401,
        reason::HTTP_403,
        reason::EXPIRED,
        reason::NO_TOKEN,
        reason::NO_REFRESH_TOKEN,
        reason::SIGN_IN_ENDED,
        reason::REFRESH_REJECTED,
        reason::REFRESH_UNAUTHORIZED,
    ] {
        assert!(evicts_reading(why), "{why}");
    }
    for why in [
        reason::HTTP_429,
        reason::HTTP_5XX,
        reason::TIMEOUT,
        reason::TRANSPORT,
        reason::UNPARSEABLE,
        reason::REFRESH_FAILED,
        reason::REFRESH_BUSY,
        reason::RETRY_BUSY,
    ] {
        assert!(!evicts_reading(why), "{why}");
    }
}

#[test]
fn issue_3726_a_new_sign_in_is_not_served_the_old_reading() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let _env = EnvGuard::unset(ENV_CREDENTIAL_VARS);
    let s = setup();
    read(&usage_command_reader(&s, 300));
    let dir = s.ctx.store.root().join(NAME);
    write_token(&dir, &super::super::tests_issue_1886::fake_token());

    let signed_in = read(&usage_command_reader(&s, 300));
    assert_eq!(signed_in.source, Some(Source::Direct));
    assert_eq!(session(&signed_in), Some(2.0));
    assert_eq!(requests(&s), 2);

    let again = read(&usage_command_reader(&s, 300));
    assert_eq!(again.source, Some(Source::Cached));
    assert_eq!(session(&again), Some(2.0));
    assert_eq!(requests(&s), 2);
}

#[test]
fn issue_3726_a_served_reading_is_not_recorded_again() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let _env = EnvGuard::unset(ENV_CREDENTIAL_VARS);
    let s = setup();
    read(&usage_command_reader(&s, 300));
    let hit = read(&rotator_reader(&s, 300));
    assert_eq!(hit.source, Some(Source::Cached));
    let usage = s.state.load_usage();
    assert!(
        !usage.accounts.contains_key(NAME),
        "{:?}",
        usage.accounts.keys().collect::<Vec<_>>()
    );
    assert_eq!(requests(&s), 1);
}

/// The kept record of a credits-on login holds no `extra_usage` shape, and
/// `profile usage --spend` probes the spend only of a direct row with one.
/// So with a spend probe to follow, the kept reading is not served and the
/// login is read directly, giving the row the spend pass selects. Without
/// one, the kept reading is served and its spend is `not_probed`, as a
/// direct credits-on row's is without `--spend`.
#[test]
fn issue_3726_a_kept_credits_on_reading_is_read_again_when_spend_is_probed() {
    use crate::commands::profile::usage_source::Spend;
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let _env = EnvGuard::unset(ENV_CREDENTIAL_VARS);
    let s = setup();
    s.credits.store(true, Ordering::SeqCst);
    // A `profile usage` read records nothing in `usage.json`, so no
    // passive reading comes first and the kept record is what is served.
    let first = read(&usage_command_reader(&s, 300));
    assert_eq!(first.source, Some(Source::Direct));
    assert!(first.extra_shape.is_some());
    assert_eq!(requests(&s), 1);

    let served = read(&usage_command_reader(&s, 300));
    assert_eq!(served.source, Some(Source::Cached));
    assert_eq!(served.spend, Spend::NotProbed);
    assert_eq!(requests(&s), 1);

    let mut spend_run = usage_command_reader(&s, 300);
    spend_run.env.spend_probe = true;
    let probed = read(&spend_run);
    assert_eq!(requests(&s), 2, "a --spend run sends its own request");
    assert_eq!(probed.source, Some(Source::Direct));
    assert!(
        probed.extra_shape.is_some(),
        "the spend pass selects a direct row with a shape"
    );
    assert_eq!(probed.spend, Spend::NotProbed);
    assert_eq!(session(&probed), Some(2.0));
}

/// A credits-off reading has no spend to probe, so it is served even when a
/// spend probe follows.
#[test]
fn issue_3726_a_kept_credits_off_reading_is_served_when_spend_is_probed() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let _env = EnvGuard::unset(ENV_CREDENTIAL_VARS);
    let s = setup();
    read(&usage_command_reader(&s, 300));
    let mut spend_run = usage_command_reader(&s, 300);
    spend_run.env.spend_probe = true;
    let served = read(&spend_run);
    assert_eq!(served.source, Some(Source::Cached));
    assert_eq!(requests(&s), 1);
}

/// A kept reading whose session window has reset since its request is read
/// again, even within the bound.
#[test]
fn issue_3726_a_reading_whose_window_has_reset_is_read_again() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let _env = EnvGuard::unset(ENV_CREDENTIAL_VARS);
    let s = setup();
    read(&usage_command_reader(&s, 300));
    let path = record(&s);
    let mut doc: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let past = chrono::Utc::now().timestamp() - 1;
    doc["report"]["session"]["resets_at"] = json!(past);
    let name = path.file_name().unwrap().to_str().unwrap();
    amplihack_utils::secure_files::write_private_atomic(
        path.parent().unwrap(),
        name,
        doc.to_string().as_bytes(),
    )
    .unwrap();

    let again = read(&usage_command_reader(&s, 300));
    assert_eq!(again.source, Some(Source::Direct));
    assert_eq!(session(&again), Some(2.0));
    assert_eq!(requests(&s), 2);
}

/// A live 429 retry deadline for the login is reported in place of a kept
/// reading, as it is for a passive one, and nothing is sent.
#[test]
fn issue_3726_a_live_retry_deadline_is_reported_in_place_of_a_kept_reading() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let _env = EnvGuard::unset(ENV_CREDENTIAL_VARS);
    let s = setup();
    read(&usage_command_reader(&s, 300));
    // A fresh read is refused with a retry deadline; the kept reading stays.
    s.status.store(429, Ordering::SeqCst);
    let refused = read(&usage_command_reader(&s, 0));
    assert!(refused.error.is_some());
    let until = refused.retry_until_ms.expect("a saved retry deadline");
    assert_eq!(requests(&s), 2);

    let held = read(&usage_command_reader(&s, 300));
    assert_ne!(held.source, Some(Source::Cached));
    assert!(held.error.is_some());
    assert_eq!(held.retry_until_ms, Some(until));
    assert!(held.retry_held);
    assert_eq!(requests(&s), 2);
}

/// Issue #3392: another host may be using the live login, so its row is
/// always read from the endpoint, by `profile usage` and by the rotator,
/// even while a reading of the same token within the bound is kept, whether
/// a profile holds the login or not.
#[test]
fn issue_3392_the_live_row_is_never_served_the_kept_reading() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let _env = EnvGuard::unset(ENV_CREDENTIAL_VARS);
    let s = setup();
    let claude = s.ctx.home.join(".claude");
    fs::create_dir_all(&claude).unwrap();
    fs::set_permissions(&claude, fs::Permissions::from_mode(0o700)).unwrap();
    write_token(&claude, &super::super::tests_issue_1886::fake_token());

    let first = read_live(&usage_command_reader(&s, 300));
    assert_eq!(first.source, Some(Source::Direct));
    assert!(first.error.is_none(), "{:?}", first.error);
    assert_eq!(requests(&s), 1);

    let again = read_live(&usage_command_reader(&s, 300));
    assert_eq!(again.source, Some(Source::Direct));
    assert_eq!(session(&again), Some(2.0));
    assert_eq!(requests(&s), 2);

    let rotator = read_live(&rotator_reader(&s, 300));
    assert_eq!(rotator.source, Some(Source::Direct));
    assert_eq!(session(&rotator), Some(3.0));
    assert_eq!(requests(&s), 3);

    // The same login read as one no profile holds (`RowReader::home`), as
    // the rotator reads an unowned live login: each read within the bound
    // still sends its own request.
    for (n, figure) in [(4, 4.0), (5, 5.0)] {
        let home = rotator_reader(&s, 300).home();
        assert_eq!(home.source, Some(Source::Direct));
        assert_eq!(session(&home), Some(figure));
        assert_eq!(requests(&s), n);
    }
}
