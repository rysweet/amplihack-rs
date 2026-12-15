//! Issue #3813: `profile usage` reads an excluded login's usage with the
//! access token stored for it and nothing else, and the rotator still never
//! reads or chooses that login.
//!
//! Each test runs the real binary on the rotate `Fixture` (private HOME and
//! profile root, asserted isolated) in the default probe mode, except one
//! (issue #3849) that runs in the `direct` mode. A loopback
//! stand-in serves the usage, identity and token URLs and records each
//! request: method, path, the profile whose access token was the bearer and
//! the profile whose refresh token a token request sent. Every login holds
//! its own `SENTINEL-` access and refresh tokens, which must never appear in
//! output or the rotate log. A recording `claude` over the fixture's fake
//! logs every start. `spare` is the excluded login throughout.

#![cfg(target_os = "linux")]

use crate::support::exec_stub::{copy_executable, write_executable};
use crate::support::profile_rotate::{Fixture, private_file, text};
use crate::support::wait::output_within;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Output;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

/// The excluded login.
const X: &str = "spare";
const ACCESS: &str = "SENTINEL-ACCESS-";
const REFRESH: &str = "SENTINEL-REFRESH-";

// --- the stand-in -----------------------------------------------------------

/// One request the stand-in received.
#[derive(Debug, Clone)]
struct Req {
    method: String,
    path: String,
    /// The profile whose access token was the bearer.
    bearer: Option<String>,
    /// The profile whose refresh token a token request sent.
    refresh: Option<String>,
}

impl Req {
    fn for_profile(&self, p: &str) -> bool {
        self.bearer.as_deref() == Some(p) || self.refresh.as_deref() == Some(p)
    }
}

/// `(session, week)` per profile, and when each window resets.
#[derive(Clone)]
struct Figures {
    usage: Vec<(&'static str, u32, u32)>,
    session_reset: i64,
    week_reset: i64,
}

/// A loopback stand-in for the usage, identity and token URLs. It answers
/// usage and identity for each login's access token and refuses every
/// token request.
struct StandIn {
    base: String,
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    log: Arc<Mutex<Vec<Req>>>,
    figures: Figures,
}

fn header_value(line: &str, key: &str) -> Option<String> {
    let (k, v) = line.split_once(':')?;
    k.trim()
        .eq_ignore_ascii_case(key)
        .then(|| v.trim().to_string())
}

fn serve(mut stream: TcpStream, log: &Mutex<Vec<Req>>, figures: &Figures) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut first = String::new();
    if reader.read_line(&mut first).unwrap_or(0) == 0 {
        return; // the wake-up connection
    }
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or_default().to_string();
    let path = parts.next().unwrap_or_default().to_string();
    let (mut bearer, mut length) = (None, 0usize);
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
            break;
        }
        if let Some(v) = header_value(&line, "content-length") {
            length = v.parse().unwrap_or(0);
        }
        if let Some(v) = header_value(&line, "authorization") {
            bearer = v
                .strip_prefix("Bearer ")
                .and_then(|t| t.strip_prefix(ACCESS))
                .map(str::to_string);
        }
    }
    let mut refresh = None;
    if (1..=65536).contains(&length) {
        let mut raw = vec![0; length];
        if reader.read_exact(&mut raw).is_ok() {
            let body = String::from_utf8_lossy(&raw).into_owned();
            refresh = body
                .find(REFRESH)
                .map(|at| &body[at + REFRESH.len()..])
                .map(|rest| {
                    rest.split(['"', '&'])
                        .next()
                        .unwrap_or_default()
                        .to_string()
                });
        }
    }
    log.lock().unwrap().push(Req {
        method: method.clone(),
        path: path.clone(),
        bearer: bearer.clone(),
        refresh,
    });
    let at = |s: i64| chrono::DateTime::from_timestamp(s, 0).unwrap().to_rfc3339();
    let figures_of = |p: &str| figures.usage.iter().find(|(n, _, _)| *n == p).copied();
    let (status, body) = match (bearer.as_deref(), method.as_str()) {
        (Some(p), "GET") if path.starts_with("/api/oauth/profile") => (
            "200 OK",
            serde_json::json!({"account": {"uuid": format!("uuid-{p}"),
                "email": format!("{p}@example.com")}}),
        ),
        (Some(p), "GET") if path.starts_with("/api/oauth/usage") => match figures_of(p) {
            Some((_, s, w)) => (
                "200 OK",
                serde_json::json!({
                    "five_hour": {"utilization": s, "resets_at": at(figures.session_reset)},
                    "seven_day": {"utilization": w, "resets_at": at(figures.week_reset)}
                }),
            ),
            None => ("401 Unauthorized", serde_json::json!({"error": "stand-in"})),
        },
        _ => ("401 Unauthorized", serde_json::json!({"error": "stand-in"})),
    };
    let body = body.to_string();
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
         Connection: close\r\n\r\n{body}",
        body.len()
    );
}

impl StandIn {
    fn new(usage: &[(&'static str, u32, u32)]) -> Self {
        let now = chrono::Utc::now().timestamp();
        let figures = Figures {
            usage: usage.to_vec(),
            session_reset: now + 3 * 3600,
            week_reset: now + 3 * 86_400,
        };
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let log = Arc::new(Mutex::new(Vec::new()));
        let (stopping, logging, answers) = (Arc::clone(&stop), Arc::clone(&log), figures.clone());
        let thread = std::thread::spawn(move || {
            for stream in listener.incoming() {
                if stopping.load(Ordering::SeqCst) {
                    break;
                }
                if let Ok(s) = stream {
                    serve(s, &logging, &answers);
                }
            }
        });
        Self {
            base: format!("http://{addr}"),
            addr,
            stop,
            thread: Some(thread),
            log,
            figures,
        }
    }

    fn requests(&self) -> Vec<Req> {
        self.log.lock().unwrap().clone()
    }

    fn clear(&self) {
        self.log.lock().unwrap().clear();
    }

    fn for_profile(&self, p: &str) -> Vec<Req> {
        self.requests()
            .into_iter()
            .filter(|r| r.for_profile(p))
            .collect()
    }
}

impl Drop for StandIn {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // Wakes the blocking `accept`, which then sees `stop`.
        let _ = TcpStream::connect(self.addr);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

// --- the fixture --------------------------------------------------------------

/// Writes `p`'s login with its own sentinel tokens.
fn sentinel_login(path: &Path, p: &str, expires_at_ms: i64) {
    assert!(path.starts_with(std::env::temp_dir()));
    private_file(
        path,
        &serde_json::json!({"claudeAiOauth": {
            "accessToken": format!("{ACCESS}{p}"),
            "refreshToken": format!("{REFRESH}{p}"),
            "expiresAt": expires_at_ms,
            "subscriptionType": "max"
        }})
        .to_string(),
    );
}

fn in_an_hour_ms() -> i64 {
    chrono::Utc::now().timestamp_millis() + 3_600_000
}

/// `work` live in `~/.claude` and named live by the rotate ledger, `spare`
/// and `extra` parked, each with its own sentinel tokens; `spare` excluded;
/// recording on; `claude` replaced by a wrapper that logs each start.
fn fixture(usage: &[(&'static str, u32, u32)]) -> (Fixture, StandIn) {
    let f = Fixture::new();
    f.assert_isolated();
    sentinel_login(&f.home_login(), "work", in_an_hour_ms());
    for p in [X, "extra"] {
        sentinel_login(&f.slot(p), p, in_an_hour_ms());
    }
    let state = f.root.join(".auto-switch.d");
    for dir in [state.clone(), state.join("rotate")] {
        fs::create_dir_all(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let t = chrono::Utc::now().timestamp() - 1200;
    private_file(
        &f.rotate_dir().join("ledger.json"),
        &serde_json::json!({"version": 1, "live": "work", "account": "uuid-work",
            "since": t, "swapped_at": t})
        .to_string(),
    );
    let fake = f.tools.join("claude");
    copy_executable(&fake, &f.tools.join("claude.real"));
    write_executable(
        &fake,
        "#!/bin/sh\n\
         printf '%s %s\\n' \"${CLAUDE_CONFIG_DIR-<unset>}\" \"$*\" >> \"$RECORD_DIR/claude-starts\"\n\
         exec \"$(dirname \"$0\")/claude.real\" \"$@\"\n",
        0o755,
    );
    f.ok(&["profile", "auto-switch", "exclude", X]);
    (f, StandIn::new(usage))
}

/// Runs `amplihack <args>` against the stand-in in the default probe mode,
/// and checks that no sentinel token reached the output or the rotate log.
fn run(f: &Fixture, s: &StandIn, args: &[&str]) -> Output {
    let mut c = f.cmd(args);
    c.env("AMPLIHACK_PROFILE_USAGE_API_BASE", &s.base)
        .env(
            "AMPLIHACK_PROFILE_USAGE_TOKEN_URL",
            format!("{}/v1/oauth/token", s.base),
        )
        .env_remove("AMPLIHACK_PROFILE_USAGE_PROBE");
    let out = output_within(&format!("`amplihack {}`", args.join(" ")), &mut c);
    for shown in [text(&out.stdout), text(&out.stderr), f.log()] {
        assert!(!shown.contains("SENTINEL"), "a token was shown: {shown}");
    }
    out
}

fn describe(out: &Output) -> String {
    format!(
        "status {}\nstdout:\n{}\nstderr:\n{}",
        out.status,
        text(&out.stdout),
        text(&out.stderr)
    )
}

fn claude_starts(f: &Fixture) -> String {
    fs::read_to_string(f.records.join("claude-starts")).unwrap_or_default()
}

fn state_file(f: &Fixture, name: &str) -> PathBuf {
    f.root.join(".auto-switch.d").join(name)
}

fn row<'a>(rows: &'a serde_json::Value, p: &str) -> &'a serde_json::Value {
    rows.as_array()
        .unwrap_or_else(|| panic!("not an array: {rows}"))
        .iter()
        .find(|r| r["profile"] == p)
        .unwrap_or_else(|| panic!("no row for {p}: {rows}"))
}

/// Whether `usage.json`, the usage history or `capacity.json` names `p`.
fn recorded(f: &Fixture, p: &str) -> Vec<String> {
    let quoted = format!("\"{p}\"");
    ["usage.json", "usage-history.jsonl", "capacity.json"]
        .into_iter()
        .filter_map(|name| {
            let body = fs::read_to_string(state_file(f, name)).ok()?;
            body.contains(&quoted).then(|| format!("{name}: {body}"))
        })
        .collect()
}

/// The bytes and mtime of a file.
fn stamp(path: &Path) -> (Vec<u8>, std::time::SystemTime) {
    let meta = fs::metadata(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    (fs::read(path).unwrap(), meta.modified().unwrap())
}

// --- the behaviours -----------------------------------------------------------

#[test]
fn an_excluded_login_with_a_valid_token_shows_its_usage_read_with_that_token_only() {
    // Every other login is over the threshold, so the usage writer writes
    // `capacity.json`, and X at 96/98 would be in its `over` if counted.
    let (f, s) = fixture(&[("work", 70, 40), (X, 96, 98), ("extra", 60, 60)]);
    f.ok(&["profile", "auto-switch", "on", "--threshold", "50"]);
    let before = stamp(&f.slot(X));
    for args in [&["--json"][..], &[X, "--json"][..]] {
        s.clear();
        let _ = fs::remove_file(f.records.join("claude-starts"));
        let mut all = vec!["profile", "usage"];
        all.extend_from_slice(args);
        let out = run(&f, &s, &all);
        assert!(out.status.success(), "{}", describe(&out));
        let rows: serde_json::Value = serde_json::from_slice(&out.stdout)
            .unwrap_or_else(|e| panic!("{e}: {}", describe(&out)));
        let r = row(&rows, X);
        assert_eq!(r["state"], "excluded", "{r}");
        assert!(r["account"].is_null(), "{r}");
        assert_eq!(r["session"]["used_percentage"], 96.0, "{r}");
        assert_eq!(r["session"]["resets_at"], s.figures.session_reset, "{r}");
        assert_eq!(r["week_all"]["used_percentage"], 98.0, "{r}");
        assert_eq!(r["week_all"]["resets_at"], s.figures.week_reset, "{r}");

        // One usage GET with X's stored token; no refresh, no identity read.
        let reqs = s.for_profile(X);
        assert_eq!(reqs.len(), 1, "{args:?}: {reqs:?}");
        assert_eq!(reqs[0].method, "GET", "{reqs:?}");
        assert!(reqs[0].path.starts_with("/api/oauth/usage"), "{reqs:?}");
        assert_eq!(reqs[0].bearer.as_deref(), Some(X), "{reqs:?}");
        let all_reqs = s.requests();
        assert!(
            !all_reqs
                .iter()
                .any(|r| r.path.starts_with("/v1/oauth/token")),
            "{all_reqs:?}"
        );
        assert!(
            !all_reqs
                .iter()
                .any(|r| r.path.starts_with("/api/oauth/profile")),
            "{all_reqs:?}"
        );
        assert_eq!(claude_starts(&f), "", "no claude started");

        assert_eq!(stamp(&f.slot(X)), before, "the login file is unchanged");
        let lock = f.root.join(X).join(".oauth_refresh.lock");
        assert!(fs::symlink_metadata(&lock).is_err(), "no refresh lock");
        assert_eq!(recorded(&f, X), Vec::<String>::new());
    }
    // The other logins were recorded and counted.
    let capacity: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(state_file(&f, "capacity.json")).unwrap())
            .unwrap();
    assert_eq!(
        capacity["over"],
        serde_json::json!(["extra", "work"]),
        "{capacity}"
    );
}

#[test]
fn an_excluded_login_with_an_expired_token_is_not_refreshed_and_nothing_is_sent() {
    let (f, s) = fixture(&[("work", 30, 40), (X, 96, 98), ("extra", 50, 50)]);
    let an_hour_ago = chrono::Utc::now().timestamp_millis() - 3_600_000;
    sentinel_login(&f.slot(X), X, an_hour_ago);
    let before = stamp(&f.slot(X));
    let out = run(&f, &s, &["profile", "usage", X, "--json"]);
    assert!(out.status.success(), "{}", describe(&out));
    let rows: serde_json::Value =
        serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{e}: {}", describe(&out)));
    let r = row(&rows, X);
    // Issue #3849: an expired stored sign-in is named as the sign-in, not
    // as the exclude list.
    assert_eq!(r["state"], "sign-in expired", "{r}");
    assert!(r["not_refreshed"].is_string(), "{r}");
    for key in ["session", "week_all", "error"] {
        assert!(r[key].is_null(), "{key}: {r}");
    }
    assert_eq!(r["week_models"], serde_json::json!([]), "{r}");
    assert!(s.requests().is_empty(), "{:?}", s.requests());
    assert_eq!(stamp(&f.slot(X)), before, "the login file is unchanged");
    assert_eq!(claude_starts(&f), "", "no claude started");
}

/// Issue #3849: `work` is not listed and is live, so its login is read in
/// `~/.claude`, where amplihack never refreshes it. In the `direct` probe
/// mode nothing falls back, so with an expired token on disk the row is
/// named by its sign-in, keeps its `error` value, and nothing is sent.
#[test]
fn an_unlisted_login_with_an_expired_token_is_named_by_its_sign_in_in_direct_mode() {
    let (f, s) = fixture(&[("work", 30, 40), (X, 96, 98), ("extra", 50, 50)]);
    let an_hour_ago = chrono::Utc::now().timestamp_millis() - 3_600_000;
    sentinel_login(&f.home_login(), "work", an_hour_ago);
    let before = stamp(&f.home_login());
    let mut c = f.cmd(&["profile", "usage", "work", "--json"]);
    c.env("AMPLIHACK_PROFILE_USAGE_API_BASE", &s.base)
        .env(
            "AMPLIHACK_PROFILE_USAGE_TOKEN_URL",
            format!("{}/v1/oauth/token", s.base),
        )
        .env("AMPLIHACK_PROFILE_USAGE_PROBE", "direct");
    let out = output_within("`amplihack profile usage work --json`", &mut c);
    assert!(out.status.success(), "{}", describe(&out));
    assert!(
        !text(&out.stdout).contains("SENTINEL"),
        "{}",
        describe(&out)
    );
    let rows: serde_json::Value =
        serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{e}: {}", describe(&out)));
    let r = row(&rows, "work");
    assert_eq!(r["state"], "sign-in expired", "{r}");
    assert_eq!(r["source"], "direct", "{r}");
    assert!(r["error"].is_string(), "{r}");
    assert!(r["session"].is_null(), "{r}");
    assert!(s.for_profile("work").is_empty(), "{:?}", s.requests());
    assert_eq!(
        stamp(&f.home_login()),
        before,
        "the login file is unchanged"
    );
    assert_eq!(claude_starts(&f), "", "no claude started");
}

/// Issue #3849: an API-key profile's login file is `{}`. It has no sign-in
/// to renew, so when listed it stays `excluded`, and nothing is sent.
#[test]
fn an_excluded_api_key_profile_stays_excluded_and_nothing_is_sent() {
    let (f, s) = fixture(&[("work", 30, 40), (X, 96, 98), ("extra", 50, 50)]);
    private_file(&f.slot(X), "{}");
    let out = run(&f, &s, &["profile", "usage", X, "--json"]);
    assert!(out.status.success(), "{}", describe(&out));
    let rows: serde_json::Value =
        serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{e}: {}", describe(&out)));
    let r = row(&rows, X);
    assert_eq!(r["state"], "excluded", "{r}");
    assert!(r["not_refreshed"].is_null(), "{r}");
    assert!(s.requests().is_empty(), "{:?}", s.requests());
    assert_eq!(claude_starts(&f), "", "no claude started");
}

/// Issue #3849: in the default probe order an unlisted login whose direct
/// read stopped on an expired token falls back to `claude`. When that
/// fallback times out, the row keeps the state the fallback read gave: the
/// unlisted rule applies only to a row whose source is `direct`.
#[test]
fn an_unlisted_expired_login_whose_fallback_times_out_keeps_the_fallback_state() {
    let (f, s) = fixture(&[("work", 30, 40), (X, 96, 98), ("extra", 50, 50)]);
    let an_hour_ago = chrono::Utc::now().timestamp_millis() - 3_600_000;
    sentinel_login(&f.home_login(), "work", an_hour_ago);
    // The version check is answered; every read hangs past the timeout.
    write_executable(
        &f.tools.join("claude"),
        "#!/bin/sh\n\
         [ \"$1\" = --version ] && exec \"$(dirname \"$0\")/claude.real\" \"$@\"\n\
         printf '%s %s\\n' \"${CLAUDE_CONFIG_DIR-<unset>}\" \"$*\" >> \"$RECORD_DIR/claude-starts\"\n\
         exec sleep 30\n",
        0o755,
    );
    let out = run(
        &f,
        &s,
        &["profile", "usage", "work", "--json", "--timeout-secs", "1"],
    );
    assert!(out.status.success(), "{}", describe(&out));
    let rows: serde_json::Value =
        serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{e}: {}", describe(&out)));
    let r = row(&rows, "work");
    assert_eq!(r["source"], "fallback", "{r}");
    assert_eq!(r["state"], "timeout", "{r}");
    assert_ne!(claude_starts(&f), "", "the fallback started claude");
}

#[test]
fn a_rotate_cycle_never_reads_or_chooses_the_excluded_login() {
    // X has the most room of all, so only its exclusion keeps it out.
    let (f, s) = fixture(&[("work", 90, 40), (X, 1, 1), ("extra", 50, 50)]);
    let out = run(&f, &s, &["profile", "rotate"]);
    let log = f.log();
    assert!(out.status.success(), "{}\nlog:\n{log}", describe(&out));
    assert!(s.for_profile(X).is_empty(), "{:?}", s.for_profile(X));
    let live = f.ledger().unwrap()["live"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert_eq!(
        live, "extra",
        "the cycle moved to the best other login: {log}"
    );
    let home = fs::read_to_string(f.home_login()).unwrap();
    assert!(
        !home.contains(&format!("{ACCESS}{X}\"")),
        "~/.claude is X: {log}"
    );
    let over = fs::read_to_string(state_file(&f, "capacity.json"))
        .ok()
        .and_then(|b| serde_json::from_str::<serde_json::Value>(&b).ok())
        .map(|c| c["over"].clone());
    assert!(
        !over.as_ref().is_some_and(|o| o.to_string().contains(X)),
        "{over:?}"
    );
    let usage = fs::read_to_string(state_file(&f, "usage.json")).unwrap_or_default();
    assert!(!usage.contains(&format!("\"{X}\"")), "{usage}");
}
