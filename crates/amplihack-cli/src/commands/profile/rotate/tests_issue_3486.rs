//! Issue #3486: the rotator's successful direct reads are stored where the
//! passive step of `profile usage` finds them, as `direct` and at the time
//! they were read, so another caller uses them instead of a request. With
//! passive readings off, the request is made. A 429 with no retry deadline
//! is logged once per run of them. The file keeps `version` 1, and a build
//! rejects the whole file when it finds a source it does not know, which is
//! what a build from before `direct` does with a `direct` entry.
//!
//! Every test uses a private profile root and home in a temporary folder and
//! a loopback stand-in for the usage endpoint with a fake token. No process
//! environment is set.

use super::cycle::Ctx;
use super::decide::target_seen::tests_issue_2910_fixture::{clock, set_clock};
use super::measure::{self, probe_reading::NoDeadline};
use super::{TuneFlags, settings};
use crate::commands::profile::auto_switch::kit::{ReadingSource, State, USAGE};
use crate::commands::profile::auto_switch::{self, Observation, Taken};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::probe_limits::ProbeMode;
use crate::commands::profile::store::ProfileStore;
use crate::commands::profile::tests_fake_http::{FakeHttp, Reply};
use crate::commands::profile::usage_cmd::{ENV_CREDENTIAL_VARS, Probe, RowReader};
use crate::commands::profile::usage_direct::{USAGE_PATH, reason};
use crate::commands::profile::usage_parse::{UsageReport, UsageState, UsageWindow};
use crate::commands::profile::usage_source::{ClaudeGate, LazyBinary, Source, SourceEnv};
use crate::test_support::{EnvGuard, env_lock};
use serde_json::json;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::time::Duration;

const NAME: &str = "spare";

/// A private root with one profile signed in with a fake token, a private
/// home, auto-switch state, and a stand-in usage endpoint.
struct Setup {
    _tmp: tempfile::TempDir,
    ctx: Ctx,
    state: State,
    fake: FakeHttp,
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
    let token = super::super::tests_issue_1886::fake_token();
    let creds = super::super::tests_issue_1886::creds_doc(&token, 3_600_000);
    amplihack_utils::secure_files::write_private_atomic(
        &dir,
        ".credentials.json",
        creds.as_bytes(),
    )
    .unwrap();
    let state = State::new(&root).unwrap();
    state.ensure().unwrap();
    let settings = settings::resolve(&TuneFlags::default(), None, &|_| None).unwrap();
    let ctx = Ctx::new(ProfileStore::new(root), home, settings);
    let now = chrono::Utc::now().timestamp();
    let body = super::super::tests_issue_1886::usage_body(now + 3600, now + 3 * 86_400);
    let fake = FakeHttp::start(move |seen, _| {
        if seen.method == "GET" && seen.path == USAGE_PATH {
            Reply::json(200, &body)
        } else {
            Reply::json(404, &json!({}))
        }
    });
    Setup {
        _tmp: tmp,
        ctx,
        state,
        fake,
    }
}

fn env(fake: &FakeHttp, passive_max_age: u64) -> SourceEnv {
    SourceEnv {
        mode: ProbeMode::Ordered,
        passive_max_age,
        spend_probe: false,
        kept: true,
        endpoints: super::super::tests_issue_1886::endpoints(fake),
        timeout: Duration::from_secs(5),
    }
}

/// A reader set up as `profile usage` sets one up: it records nothing
/// itself, and it reads every row in order.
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

/// One rotator read of the profile, the way a cycle reads a candidate.
fn rotator_read(s: &Setup, passive_max_age: u64) -> Probe {
    let now = chrono::Utc::now().timestamp();
    let reader = measure::reader(&s.ctx, env(&s.fake, passive_max_age), 1, now);
    let name = ProfileName::parse(NAME).unwrap();
    reader.profile_with(&name, false, |_| panic!("no claude in this test"))
}

fn usage_requests(s: &Setup) -> usize {
    s.fake.count("GET", USAGE_PATH)
}

#[test]
fn issue_3486_a_rotator_read_stands_in_for_the_usage_commands_request() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let _env = EnvGuard::unset(ENV_CREDENTIAL_VARS);
    let s = setup();
    let before = chrono::Utc::now().timestamp();
    let read = rotator_read(&s, 300);
    let after = chrono::Utc::now().timestamp();
    assert_eq!(read.source, Some(Source::Direct));
    assert!(read.error.is_none(), "{:?}", read.error);
    assert_eq!(usage_requests(&s), 1);

    let stored = s.state.try_load_usage().unwrap().accounts[NAME].clone();
    assert_eq!(stored.source, ReadingSource::Direct);
    assert!(
        (before..=after).contains(&stored.observed_at),
        "{} not in {before}..={after}",
        stored.observed_at
    );

    let name = ProfileName::parse(NAME).unwrap();
    let row = usage_command_reader(&s, 300)
        .profile_with(&name, false, |_| panic!("a stored reading needs no claude"));
    assert_eq!(row.source, Some(Source::Passive));
    assert_eq!(row.report.observed_at, Some(stored.observed_at));
    assert_eq!(usage_requests(&s), 1, "no request for a stored reading");
}

/// Issue #4097: a reading a cycle makes is stored at the time the cycle's
/// clock shows, whether the system clock is behind it or ahead of it.
#[test]
fn issue_4097_a_cycles_reading_is_dated_by_the_cycles_clock() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let _env = EnvGuard::unset(ENV_CREDENTIAL_VARS);
    for apart in [-600, 600] {
        let mut s = setup();
        let at = chrono::Utc::now().timestamp() + apart;
        set_clock(at);
        s.ctx.now = clock;
        assert_eq!(rotator_read(&s, 300).source, Some(Source::Direct));
        let stored = s.state.try_load_usage().unwrap().accounts[NAME].clone();
        assert_eq!(stored.observed_at - at, 0, "the clocks are {apart} s apart");
    }
}

#[test]
fn issue_3486_with_passive_readings_off_the_request_is_made() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let _env = EnvGuard::unset(ENV_CREDENTIAL_VARS);
    let s = setup();
    let read = rotator_read(&s, 0);
    assert_eq!(read.source, Some(Source::Direct));
    assert_eq!(usage_requests(&s), 1);

    let name = ProfileName::parse(NAME).unwrap();
    let row = usage_command_reader(&s, 0).profile_with(&name, false, |_| {
        panic!("the direct read answers; no claude")
    });
    assert_eq!(row.source, Some(Source::Direct));
    assert_eq!(usage_requests(&s), 2, "passive readings off: a request");
}

#[test]
fn issue_3486_a_read_is_stored_at_its_time_never_later_than_the_recording() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let _env = EnvGuard::unset(ENV_CREDENTIAL_VARS);
    let s = setup();
    let now = chrono::Utc::now().timestamp();
    let window = |label: &str, pct| UsageWindow {
        label: label.into(),
        used_percentage: pct,
        resets_at: Some(now + 3600),
        resets_text: None,
        observed_at: None,
    };
    let o = Observation {
        profile: NAME.into(),
        account: NAME.into(),
        report: UsageReport {
            session: Some(window("session", 10.0)),
            week_all: Some(window("all models", 20.0)),
            week_models: vec![window("Fable", 30.0)],
            ..UsageReport::empty(UsageState::Ok)
        },
    };
    let load = || s.state.try_load_usage().unwrap().accounts[NAME].clone();

    let read_at = now - 40;
    let direct = Taken {
        direct: true,
        at: Some(read_at),
        ..Default::default()
    };
    auto_switch::record_taken(s.ctx.store.root(), [(&o, direct)], now).unwrap();
    let stored = load();
    assert_eq!(stored.source, ReadingSource::Direct);
    assert_eq!(stored.observed_at, read_at);
    assert_eq!(stored.week_models[0].observed_at, read_at);

    // A time after the recording is the time of recording.
    let later = Taken {
        direct: true,
        at: Some(now + 3600),
        ..Default::default()
    };
    auto_switch::record_taken(s.ctx.store.root(), [(&o, later)], now).unwrap();
    let stored = load();
    assert_eq!(stored.observed_at, now);
    assert_eq!(stored.week_models[0].observed_at, now);

    // A reading through `claude` stays a status-line reading.
    auto_switch::record_taken(s.ctx.store.root(), [(&o, Taken::default())], now).unwrap();
    assert_eq!(load().source, ReadingSource::Statusline);
}

#[test]
fn issue_3486_direct_keeps_version_1_and_an_unknown_source_rejects_the_whole_file() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let _env = EnvGuard::unset(ENV_CREDENTIAL_VARS);
    let s = setup();
    let root = s.ctx.store.root();
    let now = chrono::Utc::now().timestamp();
    let window = |label: &str, pct| UsageWindow {
        label: label.into(),
        used_percentage: pct,
        resets_at: Some(now + 3600),
        resets_text: None,
        observed_at: None,
    };
    let observation = |name: &str| Observation {
        profile: name.into(),
        account: name.into(),
        report: UsageReport {
            session: Some(window("session", 10.0)),
            week_all: Some(window("all models", 20.0)),
            ..UsageReport::empty(UsageState::Ok)
        },
    };
    let (spare, other) = (observation(NAME), observation("other"));
    let direct = Taken {
        direct: true,
        at: Some(now),
        ..Default::default()
    };
    auto_switch::record_taken(root, [(&spare, direct), (&other, Taken::default())], now).unwrap();

    let raw = fs::read_to_string(s.state.dir.join(USAGE)).unwrap();
    let doc: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(doc["version"], 1);
    assert_eq!(doc["accounts"][NAME]["source"], "direct");
    assert_eq!(doc["accounts"]["other"]["source"], "statusline");

    // A source this build does not know, as `direct` is to an older build:
    // the whole file is rejected, for both accounts.
    let unknown = raw.replace("\"direct\"", "\"newer\"");
    amplihack_utils::secure_files::write_private_atomic(&s.state.dir, USAGE, unknown.as_bytes())
        .unwrap();
    assert!(s.state.try_load_usage().is_err());
    assert!(s.state.load_usage().accounts.is_empty());

    // The next recording rewrites the file with its own reading alone.
    auto_switch::record_taken(root, [(&spare, Taken::default())], now).unwrap();
    let file = s.state.try_load_usage().unwrap();
    assert_eq!(file.accounts.keys().collect::<Vec<_>>(), [NAME]);
}

#[test]
fn issue_3486_one_line_per_run_of_429s_with_no_retry_deadline() {
    let ok = || UsageReport::empty(UsageState::Ok);
    let no_deadline = || Probe::direct_error(reason::HTTP_429);
    let with_deadline = || {
        let mut p = Probe::direct_error(reason::HTTP_429);
        p.retry_until_ms = Some(1);
        p
    };
    let fell_back = || {
        let mut p = Probe::read(ok(), Source::Fallback);
        p.direct_failure = Some(reason::HTTP_429);
        p
    };
    let passive = || Probe::read(ok(), Source::Passive);
    let direct = || Probe::read(ok(), Source::Direct);
    let transport = || Probe::direct_error(reason::TRANSPORT);
    let mut runs = NoDeadline::default();
    let steps = [
        ("a", no_deadline(), true),
        ("a", no_deadline(), false),
        ("b", fell_back(), true),
        ("a", passive(), false),
        ("a", transport(), false),
        ("a", fell_back(), false),
        ("a", direct(), false),
        ("a", no_deadline(), true),
        ("a", with_deadline(), false),
        ("a", no_deadline(), true),
        ("b", no_deadline(), false),
    ];
    let got: Vec<bool> = steps
        .iter()
        .map(|(who, p, _)| runs.starts_run(who, p))
        .collect();
    let want: Vec<bool> = steps.iter().map(|(_, _, starts)| *starts).collect();
    assert_eq!(got, want);
}
