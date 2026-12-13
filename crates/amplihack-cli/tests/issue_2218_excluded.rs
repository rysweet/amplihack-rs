//! Issue #2218: a profile in the auto-switch `exclude` list is never probed
//! and its token is never refreshed, by any command.
//!
//! Every test runs the real binary on the rotate `Fixture` (temporary HOME and
//! profile root, asserted isolated) with `AMPLIHACK_PROFILE_USAGE_API_BASE` and
//! `_TOKEN_URL` pointed at a loopback endpoint that records each request: its
//! method, path, bearer token and, for a token request, the refresh token sent.
//! Each fake login has its own access and refresh token, so a request "for C"
//! is one that carries C's token. Credentials are fake; nothing reads the
//! real `~/.claude`, `~/.amplihack` or profile root.
//!
//! Besides the request log, each test compares C's credential file (bytes and
//! mtime) before and after. No test sleeps or waits on a wall-clock window:
//! the endpoint blocks on `accept` and is stopped by one wake-up connection.
//!
//! Contract (see "Excluded profiles" and "Rotate excluded live profile" in
//! docs/reference/profile-command.md):
//! - `profile usage`, with or without names, reads C with its stored access
//!   token only (issue #3813): at most one usage request, and no token or
//!   identity request. C's row stays `excluded`. It writes no history or
//!   `usage.json` entry for C, leaves C out of the summary and exits 0. An
//!   unknown name still wins. With an unreadable `.auto-switch`, nothing is
//!   read at all.
//! - `profile verify` prints `C: excluded (not probed)`, and for an excluded
//!   live profile `~/.claude: excluded (not probed), live profile C`.
//! - The rotator never sends any request with C's token (usage, token or
//!   identity), on the first cycle or any later one. An excluded live C is
//!   found from local files only ("Local proof of an excluded live login":
//!   the ledger, `~/.claude.json` against C's record, or byte-identical
//!   credentials) and moved off on the first cycle; the incoming target is
//!   still verified over the network. C is never swapped back, and with no
//!   candidate the cycle raises ALERT `excluded-live` and C stays in
//!   `~/.claude`. An expired excluded live login is not refreshed. An
//!   excluded candidate gets no request at all. Under a suspected hand change
//!   C's folder is never overwritten.
//! - The status line, `rotate status` and the usage-limit wait make no request.

#![cfg(target_os = "linux")]

use crate::support::profile_rotate::{Fixture, account_json, private_file, text};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

const TOKEN_PREFIX: &str = "fake-task2218-";
const REFRESH_PREFIX: &str = "fake-task2218-refresh-";
const UNTRUSTED: &str = "auto-switch config invalid; exclude list applied, other settings ignored";
const UNREADABLE: &str = "auto-switch config unreadable or unsafe; every profile treated as \
     excluded, none probed or refreshed";

// --- the recording endpoint ---------------------------------------------------

/// One request the fake endpoint received.
#[derive(Debug, Clone)]
struct Req {
    method: String,
    path: String,
    /// The profile whose access token was the bearer, if any.
    bearer: Option<String>,
    /// The profile whose refresh token a token request sent, if any.
    refresh: Option<String>,
}

impl Req {
    /// Whether this request was made for profile `p`.
    fn for_profile(&self, p: &str) -> bool {
        self.bearer.as_deref() == Some(p) || self.refresh.as_deref() == Some(p)
    }
    fn is_usage(&self) -> bool {
        self.path.starts_with("/api/oauth/usage")
    }
    fn is_token(&self) -> bool {
        self.path.starts_with("/v1/oauth/token")
    }
    fn is_identity(&self) -> bool {
        self.method == "GET" && self.path.starts_with("/api/oauth/profile")
    }
}

/// A loopback endpoint that answers identity and usage for each fake token
/// and refuses every refresh, recording each request.
struct Endpoint {
    base: String,
    addr: std::net::SocketAddr,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    log: Arc<Mutex<Vec<Req>>>,
}

/// `(session, week)` the endpoint reports for each fixture profile.
fn utilization(p: &str) -> (u32, u32) {
    match p {
        "work" => (90, 40),
        "spare" => (10, 20),
        "extra" => (50, 50),
        _ => (10, 10),
    }
}

fn serve(mut stream: TcpStream, log: &Mutex<Vec<Req>>) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut first = String::new();
    if reader.read_line(&mut first).unwrap_or(0) == 0 {
        return; // the wake-up connection
    }
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or_default().to_string();
    let path = parts.next().unwrap_or_default().to_string();
    let mut bearer = None;
    let mut content_length = 0usize;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
            break;
        }
        if let Some((key, value)) = line.split_once(':') {
            if key.eq_ignore_ascii_case("content-length") {
                content_length = value.trim().parse().unwrap_or(0);
            }
            if key.eq_ignore_ascii_case("authorization") {
                bearer = value
                    .trim()
                    .strip_prefix("Bearer ")
                    .and_then(|t| t.strip_prefix(TOKEN_PREFIX))
                    .filter(|p| !p.starts_with("refresh-"))
                    .map(str::to_string);
            }
        }
    }
    let mut refresh = None;
    if content_length > 0 && content_length <= 65536 {
        let mut raw = vec![0; content_length];
        if reader.read_exact(&mut raw).is_ok() {
            let body = String::from_utf8_lossy(&raw).into_owned();
            let token = serde_json::from_str::<serde_json::Value>(&body)
                .ok()
                .and_then(|v| v["refresh_token"].as_str().map(str::to_string))
                .or_else(|| {
                    body.split('&')
                        .find_map(|kv| kv.strip_prefix("refresh_token=").map(str::to_string))
                });
            refresh = token
                .as_deref()
                .and_then(|t| t.strip_prefix(REFRESH_PREFIX))
                .map(str::to_string);
        }
    }
    log.lock().unwrap().push(Req {
        method: method.clone(),
        path: path.clone(),
        bearer: bearer.clone(),
        refresh,
    });
    let (status, body) = match (&bearer, method.as_str()) {
        (Some(p), "GET") if path.starts_with("/api/oauth/profile") => (
            "200 OK",
            serde_json::json!({"account": {"uuid": format!("uuid-{p}"),
                "email": format!("{p}@example.com")}}),
        ),
        (Some(p), "GET") if path.starts_with("/api/oauth/usage") => {
            let (s, w) = utilization(p);
            (
                "200 OK",
                serde_json::json!({
                    "five_hour": {"utilization": s, "resets_at":
                        (chrono::Utc::now() + chrono::Duration::hours(3)).to_rfc3339()},
                    "seven_day": {"utilization": w, "resets_at":
                        (chrono::Utc::now() + chrono::Duration::days(3)).to_rfc3339()}
                }),
            )
        }
        _ => (
            "401 Unauthorized",
            serde_json::json!({"error": "fake-only"}),
        ),
    };
    let body = body.to_string();
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
}

impl Endpoint {
    fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let log = Arc::new(Mutex::new(Vec::new()));
        let (stopping, logging) = (Arc::clone(&stop), Arc::clone(&log));
        let thread = std::thread::spawn(move || {
            for stream in listener.incoming() {
                if stopping.load(Ordering::SeqCst) {
                    break;
                }
                if let Ok(s) = stream {
                    serve(s, &logging);
                }
            }
        });
        Self {
            base: format!("http://{addr}"),
            addr,
            stop,
            thread: Some(thread),
            log,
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

    /// Points `c` at this endpoint, in direct probe mode.
    fn configure(&self, c: &mut Command) {
        c.env("AMPLIHACK_PROFILE_USAGE_API_BASE", &self.base)
            .env(
                "AMPLIHACK_PROFILE_USAGE_TOKEN_URL",
                format!("{}/v1/oauth/token", self.base),
            )
            .env("AMPLIHACK_PROFILE_USAGE_PROBE", "direct");
    }
}

impl Drop for Endpoint {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // Wakes the blocking `accept`, which then sees `stop`.
        let _ = TcpStream::connect(self.addr);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

// --- fixture ------------------------------------------------------------------

/// A credential file's bytes and mtime.
#[derive(Debug, PartialEq)]
struct Stamp(Vec<u8>, std::time::SystemTime);

fn stamp(path: &Path) -> Stamp {
    let meta = fs::metadata(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    Stamp(fs::read(path).unwrap(), meta.modified().unwrap())
}

fn fake_login(path: &Path, p: &str, expires_at: i64) {
    assert!(path.starts_with(std::env::temp_dir()));
    private_file(
        path,
        &serde_json::json!({"claudeAiOauth": {
            "accessToken": format!("{TOKEN_PREFIX}{p}"),
            "refreshToken": format!("{REFRESH_PREFIX}{p}"),
            "expiresAt": expires_at,
            "subscriptionType": "max"
        }})
        .to_string(),
    );
}

fn in_an_hour() -> i64 {
    chrono::Utc::now().timestamp_millis() + 3_600_000
}

/// `work` live in `~/.claude` (90/40), `spare` (10/20) and `extra` (50/50)
/// logged in, each with its own fake tokens; the rotate ledger names `work`
/// live; recording is on.
fn fixture() -> (Fixture, Endpoint) {
    let f = Fixture::new();
    f.assert_isolated();
    fake_login(&f.home_login(), "work", in_an_hour());
    fake_login(&f.slot("spare"), "spare", in_an_hour());
    fake_login(&f.slot("extra"), "extra", in_an_hour());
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
    (f, Endpoint::new())
}

fn exclude(f: &Fixture, names: &[&str]) {
    let mut args = vec!["profile", "auto-switch", "exclude"];
    args.extend_from_slice(names);
    f.ok(&args);
}

/// Runs `amplihack <args>` against `ep`. No fake token ever reaches output.
fn run(f: &Fixture, ep: &Endpoint, args: &[&str]) -> Output {
    let mut c = f.cmd(args);
    ep.configure(&mut c);
    let out = c.output().unwrap();
    for value in [text(&out.stdout), text(&out.stderr), f.log()] {
        assert!(!value.contains(TOKEN_PREFIX), "fake token leaked: {value}");
    }
    out
}

fn usage(f: &Fixture, ep: &Endpoint, args: &[&str]) -> Output {
    let mut all = vec!["profile", "usage"];
    all.extend_from_slice(args);
    run(f, ep, &all)
}

fn describe(out: &Output) -> String {
    format!(
        "status {}\nstdout:\n{}\nstderr:\n{}",
        out.status,
        text(&out.stdout),
        text(&out.stderr)
    )
}

fn assert_no_request_for(ep: &Endpoint, p: &str) {
    let reqs = ep.for_profile(p);
    assert!(reqs.is_empty(), "requests made for excluded {p}: {reqs:?}");
}

/// Issue #3813: `profile usage` read excluded `p` with its stored access
/// token only: one usage GET with that token, and no token or identity
/// request for `p`.
fn assert_stored_token_read(ep: &Endpoint, p: &str) {
    let reqs = ep.for_profile(p);
    assert!(
        reqs.len() == 1
            && reqs[0].method == "GET"
            && reqs[0].is_usage()
            && reqs[0].bearer.as_deref() == Some(p),
        "one usage read with {p}'s stored token: {reqs:?}"
    );
    assert!(!reqs.iter().any(|r| r.is_token() || r.is_identity()));
}

fn history(f: &Fixture) -> PathBuf {
    f.root.join(".auto-switch.d/usage-history.jsonl")
}

fn usage_file(f: &Fixture) -> PathBuf {
    f.root.join(".auto-switch.d/usage.json")
}

/// The row of `p` in a `profile usage --json` array.
fn json_row(rows: &serde_json::Value, p: &str) -> serde_json::Value {
    rows.as_array()
        .unwrap_or_else(|| panic!("not an array: {rows}"))
        .iter()
        .find(|r| r["profile"] == p)
        .unwrap_or_else(|| panic!("no row for {p}: {rows}"))
        .clone()
}

// --- profile usage (R1, R2) ---------------------------------------------------

#[test]
fn usage_with_no_names_reads_the_excluded_profile_with_its_stored_token_only() {
    let (f, ep) = fixture();
    exclude(&f, &["spare"]);
    let before = stamp(&f.slot("spare"));
    let out = usage(&f, &ep, &[]);
    assert!(out.status.success(), "{}", describe(&out));
    let stdout = text(&out.stdout);
    let row = stdout
        .lines()
        .find(|l| l.trim_start().starts_with("spare"))
        .unwrap_or_else(|| panic!("spare is still listed: {stdout}"));
    assert!(row.contains("excluded"), "{row}");
    assert!(row.contains("10%") && row.contains("20%"), "{row}");
    assert_stored_token_read(&ep, "spare");
    assert_eq!(f.usage_probes("spare"), 0, "no `claude /usage` for spare");
    assert_eq!(stamp(&f.slot("spare")), before, "spare's login untouched");
    // The others are still probed.
    assert!(
        ep.requests()
            .iter()
            .any(|r| r.is_usage() && r.for_profile("extra")),
        "extra probed: {:?}",
        ep.requests()
    );
}

#[test]
fn usage_table_view_shows_the_excluded_state() {
    let (f, ep) = fixture();
    exclude(&f, &["spare"]);
    let out = usage(&f, &ep, &["--table"]);
    assert!(out.status.success(), "{}", describe(&out));
    let stdout = text(&out.stdout);
    let row = stdout
        .lines()
        .find(|l| l.trim_start().starts_with("spare"))
        .unwrap_or_else(|| panic!("{stdout}"));
    assert!(row.contains("excluded"), "STATE column: {row}");
    assert!(row.contains("10%") && row.contains("20%"), "{row}");
    assert!(row.contains("n/a"), "SPEND column: {row}");
    assert_stored_token_read(&ep, "spare");
}

#[test]
fn usage_json_gives_the_excluded_row_its_read_figures_and_no_account_or_cached_figures() {
    let (f, ep) = fixture();
    // A reading recorded before the exclusion must not reappear.
    let first = usage(&f, &ep, &["--json"]);
    assert!(first.status.success(), "{}", describe(&first));
    exclude(&f, &["spare"]);
    ep.clear();
    let out = usage(&f, &ep, &["--json"]);
    assert!(out.status.success(), "{}", describe(&out));
    let rows: serde_json::Value =
        serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{e}: {}", describe(&out)));
    let row = json_row(&rows, "spare");
    assert_eq!(row["state"], "excluded", "{row}");
    for key in ["account", "error"] {
        assert!(
            row.get(key).is_some_and(serde_json::Value::is_null),
            "{key} present and null: {row}"
        );
    }
    assert_eq!(row["source"], "direct", "{row}");
    assert_eq!(row["session"]["used_percentage"], 10.0, "{row}");
    assert_eq!(row["week_all"]["used_percentage"], 20.0, "{row}");
    assert_eq!(row["spend"], "n/a", "{row}");
    assert!(row.get("cached").is_none(), "no cached figures: {row}");
    let shown = row.to_string();
    assert!(!shown.contains("@example.com"), "no e-mail: {shown}");
    assert!(!shown.contains("uuid-"), "no account: {shown}");
    // Excluded rows sort last.
    let last = rows.as_array().unwrap().last().unwrap();
    assert_eq!(last["profile"], "spare", "excluded row last: {rows}");
    assert_stored_token_read(&ep, "spare");
}

#[test]
fn usage_naming_an_excluded_profile_reads_it_with_its_stored_token_and_reports_the_others() {
    let (f, ep) = fixture();
    exclude(&f, &["spare"]);
    let before = stamp(&f.slot("spare"));
    let out = usage(&f, &ep, &["spare", "extra"]);
    // Issue #3813: a named excluded profile is no longer refused.
    assert!(out.status.success(), "{}", describe(&out));
    assert!(
        ep.requests()
            .iter()
            .any(|r| r.is_usage() && r.for_profile("extra")),
        "extra was probed: {:?}",
        ep.requests()
    );
    let stdout = text(&out.stdout);
    assert!(
        stdout.lines().any(|l| l.trim_start().starts_with("extra")),
        "extra still reported: {}",
        describe(&out)
    );
    assert!(
        stdout
            .lines()
            .any(|l| l.starts_with("spare") && l.contains("excluded") && l.contains("20%")),
        "spare listed as excluded, with its figures: {}",
        describe(&out)
    );
    assert_stored_token_read(&ep, "spare");
    assert_eq!(f.usage_probes("spare"), 0);
    assert_eq!(stamp(&f.slot("spare")), before);
}

#[test]
fn usage_naming_only_an_excluded_profile_exits_zero_and_reads_it_with_its_stored_token() {
    let (f, ep) = fixture();
    exclude(&f, &["spare"]);
    let out = usage(&f, &ep, &["spare"]);
    assert!(out.status.success(), "{}", describe(&out));
    assert_stored_token_read(&ep, "spare");
}

#[test]
fn an_unknown_name_still_takes_precedence_over_an_excluded_one() {
    let (f, ep) = fixture();
    exclude(&f, &["spare"]);
    let out = usage(&f, &ep, &["nope", "spare"]);
    assert_eq!(out.status.code(), Some(1), "{}", describe(&out));
    let stderr = text(&out.stderr);
    assert!(stderr.contains("nope"), "unknown profile named: {stderr}");
    assert!(
        !stderr.contains("excluded (in auto-switch exclude list)"),
        "the setup error comes first: {stderr}"
    );
    assert!(
        ep.requests().is_empty(),
        "nothing probed: {:?}",
        ep.requests()
    );
}

#[test]
fn usage_writes_no_history_and_leaves_an_old_usage_json_entry_alone() {
    let (f, ep) = fixture();
    // Before the exclusion: a whole run records spare in both files.
    let first = usage(&f, &ep, &[]);
    assert!(first.status.success(), "{}", describe(&first));
    let read_usage = |f: &Fixture| -> serde_json::Value {
        serde_json::from_slice(&fs::read(usage_file(f)).unwrap()).unwrap()
    };
    let old = read_usage(&f);
    let old_spare = old.to_string();
    assert!(old_spare.contains("\"spare\""), "recorded first: {old}");
    let lines_before = fs::read_to_string(history(&f))
        .unwrap_or_default()
        .lines()
        .count();

    exclude(&f, &["spare"]);
    ep.clear();
    let out = usage(&f, &ep, &[]);
    assert!(out.status.success(), "{}", describe(&out));
    assert_stored_token_read(&ep, "spare");

    // The history line of this run names no spare, not even as unknown.
    let hist = fs::read_to_string(history(&f)).unwrap();
    let lines: Vec<&str> = hist.lines().collect();
    assert_eq!(lines.len(), lines_before + 1, "one new line: {hist}");
    let last: serde_json::Value = serde_json::from_str(lines.last().unwrap()).unwrap();
    assert!(last["profiles"].get("spare").is_none(), "{last}");
    assert!(
        !last
            .get("unknown")
            .is_some_and(|u| u.to_string().contains("spare")),
        "{last}"
    );
    // The older usage.json entry stays exactly as it was.
    let now = read_usage(&f);
    let pick = |v: &serde_json::Value| -> serde_json::Value {
        v.get("accounts")
            .or_else(|| v.get("profiles"))
            .and_then(|p| p.get("spare"))
            .or_else(|| v.get("spare"))
            .cloned()
            .unwrap_or_else(|| panic!("no spare entry: {v}"))
    };
    assert_eq!(pick(&now), pick(&old), "old entry left as it is");
}

#[test]
fn usage_summary_leaves_the_excluded_profile_out_of_every_figure() {
    let (f, ep) = fixture();
    exclude(&f, &["spare"]);
    let out = usage(&f, &ep, &[]);
    assert!(out.status.success(), "{}", describe(&out));
    let stdout = text(&out.stdout);
    // work 90/40 and extra 50/50: 60 + 50 points of 200.
    assert!(
        stdout.contains("\nusable now           2 of 2 logins"),
        "N counts only probed logins: {stdout}"
    );
    assert!(
        stdout.contains("\nunknown              0 profiles"),
        "an excluded profile is not unknown: {stdout}"
    );
    assert!(stdout.contains("login-weeks of 2 "), "{stdout}");
}

/// A history line written before the fix, a minute ago, that reads `spare`
/// at 0/0 beside `work` and `extra`, and one rotate line before it that
/// lists `spare` as unknown.
fn seed_old_history(f: &Fixture) {
    let now = chrono::Utc::now();
    let at = |secs: i64| (now - chrono::Duration::seconds(secs)).to_rfc3339();
    let pt = |s: u8, w: u8| serde_json::json!({"s": s, "w": w, "w_reset": null});
    let lines = [
        serde_json::json!({"at": at(3 * 3600), "by": "rotate",
            "profiles": {"work": pt(80, 30), "extra": pt(40, 45)},
            "unknown": ["spare"]}),
        serde_json::json!({"at": at(60), "by": "usage",
            "profiles": {"work": pt(90, 40), "extra": pt(50, 50), "spare": pt(0, 0)},
            "unknown": []}),
    ];
    let body: String = lines.iter().map(|l| format!("{l}\n")).collect();
    private_file(&history(f), &body);
}

#[test]
fn rotate_status_does_not_count_an_excluded_profile_from_history_written_before_the_fix() {
    let (f, ep) = fixture();
    seed_old_history(&f);
    let seeded = run(&f, &ep, &["profile", "rotate", "status"]);
    assert!(
        text(&seeded.stdout).contains("login-weeks of 3 "),
        "the seeded line counts spare: {}",
        describe(&seeded)
    );
    exclude(&f, &["spare"]);
    let before = fs::read(history(&f)).unwrap();
    let out = run(&f, &ep, &["profile", "rotate", "status"]);
    assert!(out.status.success(), "{}", describe(&out));
    let stdout = text(&out.stdout);
    let line = stdout
        .lines()
        .find(|l| l.trim_start().starts_with("capacity:"))
        .unwrap_or_else(|| panic!("no capacity line: {}", describe(&out)));
    // work 40 and extra 50 used: 60 + 50 points of 2 logins.
    assert!(line.contains("headroom 1.10 login-weeks of 2 "), "{line}");
    // Issue #3765: status counts under the rotator's default line
    // (--session-at 85, --margin 5), so work at 90 has no session room and
    // only extra is usable.
    assert!(line.contains("usable 1 of 2 logins"), "{line}");
    assert!(!line.contains("spare"), "{line}");
    assert_eq!(
        fs::read(history(&f)).unwrap(),
        before,
        "history not rewritten"
    );
    assert_no_request_for(&ep, "spare");
}

#[test]
fn usage_does_not_count_an_excluded_profile_from_history_written_before_the_fix() {
    let (f, ep) = fixture();
    seed_old_history(&f);
    exclude(&f, &["spare"]);
    let out = usage(&f, &ep, &[]);
    assert!(out.status.success(), "{}", describe(&out));
    let stdout = text(&out.stdout);
    assert!(
        stdout.contains("\nusable now           2 of 2 logins"),
        "{stdout}"
    );
    assert!(stdout.contains("login-weeks of 2 "), "{stdout}");
    assert!(
        stdout.contains("\nunknown              0 profiles"),
        "an excluded profile in an old line is not unknown: {stdout}"
    );
    assert_stored_token_read(&ep, "spare");
}

#[test]
fn an_invalid_private_config_still_applies_its_exclude_list() {
    let (f, ep) = fixture();
    exclude(&f, &["spare"]);
    // A private file of yours with an unknown kind: invalid for its other
    // settings, but only you could have written its list, so it applies.
    let toggle = f.root.join(".auto-switch");
    let mut body = fs::read_to_string(&toggle).unwrap();
    body.push_str("kind=work:bogus\n");
    fs::write(&toggle, body).unwrap();
    let before = stamp(&f.slot("spare"));
    let out = usage(&f, &ep, &[]);
    let stderr = text(&out.stderr);
    assert_eq!(
        stderr.matches(UNTRUSTED).count(),
        1,
        "one warning: {}",
        describe(&out)
    );
    assert!(
        text(&out.stdout).contains("excluded"),
        "spare is shown excluded: {}",
        describe(&out)
    );
    // Its list applies, so spare is read with its stored token only.
    assert_stored_token_read(&ep, "spare");
    assert_eq!(stamp(&f.slot("spare")), before, "same bytes and mtime");
}

/// Crusty round 9: anyone who can write `.auto-switch` can remove an entry
/// as easily as add one. A file others can write whose list was rewritten
/// from `exclude=spare` to `exclude=` must not get `spare` probed or
/// refreshed: the file is unsafe, so every profile counts as excluded.
#[test]
fn a_config_others_can_write_cannot_unexclude_a_login() {
    let (f, ep) = fixture();
    exclude(&f, &["spare"]);
    let toggle = f.root.join(".auto-switch");
    let body = fs::read_to_string(&toggle).unwrap();
    assert!(body.contains("exclude=spare\n"), "{body}");
    fs::write(&toggle, body.replace("exclude=spare\n", "exclude=\n")).unwrap();
    // World-writable: the fixture's group may be the user's private group,
    // whose write bit `writable_by_others` does not count.
    fs::set_permissions(&toggle, fs::Permissions::from_mode(0o666)).unwrap();
    let stamps: Vec<Stamp> = ["spare", "extra"].map(|p| stamp(&f.slot(p))).into();
    let home = stamp(&f.home_login());
    let out = usage(&f, &ep, &[]);
    assert_eq!(
        text(&out.stderr).matches(UNREADABLE).count(),
        1,
        "one warning: {}",
        describe(&out)
    );
    assert!(!text(&out.stderr).contains(UNTRUSTED), "{}", describe(&out));
    assert!(
        ep.requests().is_empty(),
        "no request at all: {:?}\n{}",
        ep.requests(),
        describe(&out)
    );
    // A cycle pauses rather than measuring or refreshing anything.
    let _ = cycle(&f, &ep);
    let log = f.log();
    assert!(log.contains(&format!("ALERT: {PAUSED}")), "{log}");
    assert!(ep.requests().is_empty(), "{:?}\n{log}", ep.requests());
    let after: Vec<Stamp> = ["spare", "extra"].map(|p| stamp(&f.slot(p))).into();
    assert_eq!(after, stamps, "same bytes and mtime");
    assert_eq!(stamp(&f.home_login()), home);
}

/// Writes a `.auto-switch` that does not parse, mode 0600.
fn corrupt_config(f: &Fixture) {
    let toggle = f.root.join(".auto-switch");
    fs::write(&toggle, b"enabled=maybe\nexclude=spare\n").unwrap();
    fs::set_permissions(&toggle, fs::Permissions::from_mode(0o600)).unwrap();
}

#[test]
fn usage_with_an_unreadable_config_probes_and_refreshes_no_profile() {
    let (f, ep) = fixture();
    exclude(&f, &["spare"]);
    corrupt_config(&f);
    let stamps: Vec<Stamp> = ["spare", "extra"].map(|p| stamp(&f.slot(p))).into();
    let home = stamp(&f.home_login());
    let out = usage(&f, &ep, &[]);
    let stderr = text(&out.stderr);
    assert_eq!(
        stderr.matches(UNREADABLE).count(),
        1,
        "one warning: {}",
        describe(&out)
    );
    assert!(
        ep.requests().is_empty(),
        "no request at all: {:?}\n{}",
        ep.requests(),
        describe(&out)
    );
    let after: Vec<Stamp> = ["spare", "extra"].map(|p| stamp(&f.slot(p))).into();
    assert_eq!(after, stamps, "same bytes and mtime");
    assert_eq!(stamp(&f.home_login()), home);
}

#[test]
fn verify_with_an_unreadable_config_reads_no_profile() {
    let (f, ep) = fixture();
    corrupt_config(&f);
    let out = run(&f, &ep, &["profile", "verify"]);
    assert_eq!(
        text(&out.stderr).matches(UNREADABLE).count(),
        1,
        "{}",
        describe(&out)
    );
    assert!(ep.requests().is_empty(), "{:?}", ep.requests());
}

#[test]
fn a_cycle_with_an_unreadable_config_pauses_and_sends_nothing() {
    let (f, ep) = fixture();
    exclude(&f, &["work"]);
    corrupt_config(&f);
    let home = stamp(&f.home_login());
    let spare = stamp(&f.slot("spare"));
    let _ = cycle(&f, &ep);
    let log = f.log();
    assert!(log.contains(UNREADABLE), "{log}");
    assert!(log.contains(&format!("ALERT: {PAUSED}")), "{log}");
    assert!(ep.requests().is_empty(), "{:?}\n{log}", ep.requests());
    assert_eq!(live(&f), "work", "nothing moved: {log}");
    assert_eq!(stamp(&f.home_login()), home, "same bytes and mtime");
    assert_eq!(stamp(&f.slot("spare")), spare);
    assert!(
        !f.rotate_dir().join("journal.json").exists(),
        "no swap began"
    );
}

// --- profile seed-record -------------------------------------------------------

const PAUSED: &str = "auto-switch config unreadable or unsafe; rotation paused, no profile probed";

#[test]
fn a_dry_run_with_an_unreadable_config_would_pause_like_a_cycle() {
    let (f, ep) = fixture();
    exclude(&f, &["work"]);
    corrupt_config(&f);
    let home = stamp(&f.home_login());
    let out = run(&f, &ep, &["profile", "rotate", "--dry-run"]);
    let stdout = text(&out.stdout);
    assert!(
        stdout.contains(&format!("would alert: {PAUSED}")),
        "{}",
        describe(&out)
    );
    assert!(
        !stdout.lines().any(|l| l.contains("cycle")),
        "nothing measured: {}",
        describe(&out)
    );
    assert!(ep.requests().is_empty(), "{:?}", ep.requests());
    assert_eq!(stamp(&f.home_login()), home, "same bytes and mtime");
}

fn toggle_text(f: &Fixture) -> String {
    fs::read_to_string(f.root.join(".auto-switch")).unwrap()
}

#[test]
fn auto_switch_on_or_off_over_a_config_others_can_write_is_refused_without_exclude() {
    let (f, ep) = fixture();
    exclude(&f, &["spare"]);
    let toggle = f.root.join(".auto-switch");
    fs::set_permissions(&toggle, fs::Permissions::from_mode(0o666)).unwrap();
    let before = toggle_text(&f);
    // Someone else may have edited the list, so it is not kept: the user
    // must name it.
    for args in [
        &["profile", "auto-switch", "on"][..],
        &["profile", "auto-switch", "off"][..],
    ] {
        let out = run(&f, &ep, args);
        assert!(!out.status.success(), "{args:?}: {}", describe(&out));
        assert!(
            text(&out.stderr).contains("exclude list is unknown"),
            "{args:?}: {}",
            describe(&out)
        );
        assert_eq!(toggle_text(&f), before, "{args:?}: file unchanged");
    }
    f.ok(&["profile", "auto-switch", "on", "--exclude", "spare"]);
    assert!(
        toggle_text(&f).contains("exclude=spare\n"),
        "{}",
        toggle_text(&f)
    );
    assert_eq!(
        fs::metadata(&toggle).unwrap().permissions().mode() & 0o777,
        0o600,
        "rewritten private"
    );
    // The rewritten file is trusted again, and `spare` is still excluded:
    // read with its stored token only.
    let out = usage(&f, &ep, &[]);
    assert!(!text(&out.stderr).contains(UNTRUSTED), "{}", describe(&out));
    assert!(
        !text(&out.stderr).contains(UNREADABLE),
        "{}",
        describe(&out)
    );
    assert_stored_token_read(&ep, "spare");
}

#[test]
fn auto_switch_on_or_off_over_an_unparseable_config_is_refused_without_exclude() {
    let (f, ep) = fixture();
    corrupt_config(&f);
    let before = toggle_text(&f);
    for args in [
        &["profile", "auto-switch", "on"][..],
        &["profile", "auto-switch", "off"][..],
        &["profile", "auto-switch", "threshold", "50"][..],
    ] {
        let out = run(&f, &ep, args);
        assert!(!out.status.success(), "{args:?}: {}", describe(&out));
        let stderr = text(&out.stderr);
        assert!(
            stderr.contains("exclude list is unknown"),
            "{args:?}: {}",
            describe(&out)
        );
        // The hint never advises removing the file: that drops the list
        // and the rotator would probe and refresh the excluded logins.
        assert!(
            stderr.contains("hint: do not remove <root>/.auto-switch"),
            "{args:?}: {}",
            describe(&out)
        );
        assert!(
            !stderr.contains("remove <root>/.auto-switch and run"),
            "{args:?}: {}",
            describe(&out)
        );
        assert_eq!(toggle_text(&f), before, "{args:?}: file unchanged");
    }
    // Naming the list is the way out, and it is the list that is written.
    f.ok(&["profile", "auto-switch", "on", "--exclude", "spare"]);
    assert!(
        toggle_text(&f).contains("exclude=spare\n"),
        "{}",
        toggle_text(&f)
    );
}

#[test]
fn auto_switch_off_over_an_unparseable_config_takes_the_list_and_stays_off() {
    let (f, _ep) = fixture();
    corrupt_config(&f);
    f.ok(&["profile", "auto-switch", "off", "--exclude", "spare"]);
    assert_eq!(
        toggle_text(&f),
        "enabled=off\nthreshold=90\nexclude=spare\n"
    );
    // `--exclude ''` names an empty list on purpose.
    corrupt_config(&f);
    f.ok(&["profile", "auto-switch", "off", "--exclude", ""]);
    assert_eq!(toggle_text(&f), "enabled=off\nthreshold=90\nexclude=\n");
}

#[test]
fn auto_switch_status_shows_the_exclude_list_the_rotator_applies() {
    let (f, ep) = fixture();
    exclude(&f, &["spare"]);
    fs::set_permissions(
        f.root.join(".auto-switch"),
        fs::Permissions::from_mode(0o666),
    )
    .unwrap();
    let out = run(&f, &ep, &["profile", "auto-switch", "status"]);
    let line = text(&out.stdout)
        .lines()
        .find(|l| l.starts_with("exclude: "))
        .unwrap_or_default()
        .to_string();
    assert!(
        line.contains("spare") && line.contains("extra"),
        "unsafe: every profile: {}",
        describe(&out)
    );
    corrupt_config(&f);
    let out = run(&f, &ep, &["profile", "auto-switch", "status"]);
    let line = text(&out.stdout)
        .lines()
        .find(|l| l.starts_with("exclude: "))
        .unwrap_or_default()
        .to_string();
    assert!(
        line.contains("spare") && line.contains("extra"),
        "unreadable: every profile: {}",
        describe(&out)
    );
}

#[test]
fn seed_record_for_an_excluded_profile_with_no_record_sends_no_request() {
    let (f, ep) = fixture();
    exclude(&f, &["spare"]);
    let record = f.root.join(".auto-switch.d/expected/spare.json");
    if record.exists() {
        fs::remove_file(&record).unwrap();
    }
    let before = stamp(&f.slot("spare"));
    let out = run(&f, &ep, &["profile", "seed-record", "spare"]);
    assert_eq!(out.status.code(), Some(1), "{}", describe(&out));
    // The identity comes from spare's local `.claude.json` only; whatever
    // it lacks, the outcome is an existing refusal and nothing is written.
    let stderr = text(&out.stderr);
    assert!(
        stderr.contains("seed-record spare: refused: ") && stderr.contains("nothing written"),
        "{}",
        describe(&out)
    );
    assert_no_request_for(&ep, "spare");
    assert_eq!(stamp(&f.slot("spare")), before);
}

#[test]
fn seed_record_for_an_excluded_live_profile_sends_no_request() {
    let (f, ep) = fixture();
    exclude(&f, &["work"]);
    let before = stamp(&f.home_login());
    let out = run(&f, &ep, &["profile", "seed-record", "work"]);
    assert_no_request_for(&ep, "work");
    assert_eq!(stamp(&f.home_login()), before, "{}", describe(&out));
}

// --- profile verify (R3) ------------------------------------------------------

#[test]
fn verify_marks_an_excluded_profile_not_probed_and_reads_nothing_for_it() {
    let (f, ep) = fixture();
    exclude(&f, &["spare"]);
    let before = stamp(&f.slot("spare"));
    let out = run(&f, &ep, &["profile", "verify"]);
    let stdout = text(&out.stdout);
    assert!(
        stdout.lines().any(|l| l == "spare: excluded (not probed)"),
        "{}",
        describe(&out)
    );
    assert_no_request_for(&ep, "spare");
    assert_eq!(stamp(&f.slot("spare")), before);
    // The other profiles are still checked.
    assert!(
        ep.requests()
            .iter()
            .any(|r| r.is_identity() && r.for_profile("extra")),
        "{:?}",
        ep.requests()
    );
}

#[test]
fn verify_skips_the_home_row_when_the_live_profile_is_excluded() {
    let (f, ep) = fixture();
    exclude(&f, &["work"]);
    let before = stamp(&f.home_login());
    let out = run(&f, &ep, &["profile", "verify"]);
    let stdout = text(&out.stdout);
    assert!(
        stdout
            .lines()
            .any(|l| l == "~/.claude: excluded (not probed), live profile work"),
        "{}",
        describe(&out)
    );
    assert_no_request_for(&ep, "work");
    assert_eq!(stamp(&f.home_login()), before);
}

/// The ledger with no `live` field, so only rule 2 or rule 3 of the local
/// proof can name the live login.
fn drop_ledger_live(f: &Fixture) {
    let t = chrono::Utc::now().timestamp() - 1200;
    private_file(
        &f.rotate_dir().join("ledger.json"),
        &serde_json::json!({"version": 1, "since": t, "swapped_at": t}).to_string(),
    );
}

#[test]
fn verify_skips_the_home_row_when_only_claude_json_names_the_excluded_profile() {
    let (f, ep) = fixture();
    exclude(&f, &["work"]);
    drop_ledger_live(&f);
    let before = stamp(&f.home_login());
    let out = run(&f, &ep, &["profile", "verify"]);
    assert!(
        text(&out.stdout)
            .lines()
            .any(|l| l == "~/.claude: excluded (not probed), live profile work"),
        "{}",
        describe(&out)
    );
    assert_no_request_for(&ep, "work");
    assert_eq!(stamp(&f.home_login()), before);
}

#[test]
fn usage_reads_an_excluded_login_named_only_by_claude_json_with_its_stored_token_only() {
    let (f, ep) = fixture();
    exclude(&f, &["work"]);
    drop_ledger_live(&f);
    let before = stamp(&f.home_login());
    let out = usage(&f, &ep, &[]);
    assert!(out.status.success(), "{}", describe(&out));
    // Issue #3813: work's own row reads the token stored in `~/.claude`
    // once; no other profile is read against `~/.claude`.
    assert_stored_token_read(&ep, "work");
    assert_eq!(stamp(&f.home_login()), before);
}

#[test]
fn usage_marks_an_excluded_live_login_live_and_reads_it_with_its_stored_token_only() {
    // Rule 3 only: no ledger `live`, no ~/.claude.json, and ~/.claude holds
    // a byte-for-byte copy of extra's login. The excluded row is the one
    // marked live, and (issue #3813) it is read once with the token stored
    // in its own folder.
    let (f, ep) = fixture();
    exclude(&f, &["extra"]);
    drop_ledger_live(&f);
    fs::remove_file(f.home.join(".claude.json")).unwrap();
    let bytes = fs::read(f.slot("extra")).unwrap();
    fs::remove_file(f.home_login()).unwrap();
    fs::write(f.home_login(), &bytes).unwrap();
    fs::set_permissions(f.home_login(), fs::Permissions::from_mode(0o600)).unwrap();
    let before = stamp(&f.home_login());
    let out = usage(&f, &ep, &["--json"]);
    assert!(out.status.success(), "{}", describe(&out));
    let rows: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let extra = json_row(&rows, "extra");
    assert_eq!(extra["state"], "excluded", "{rows}");
    assert_eq!(extra["live_in"], "~/.claude", "{rows}");
    let others_live = rows
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["profile"] != "extra" && !r["live_in"].is_null())
        .count();
    assert_eq!(others_live, 0, "only extra is live: {rows}");
    assert_stored_token_read(&ep, "extra");
    ep.clear();
    let bar = usage(&f, &ep, &[]);
    assert!(
        text(&bar.stdout)
            .lines()
            .any(|l| l.starts_with("extra (live)") && l.contains("excluded")),
        "{}",
        describe(&bar)
    );
    assert_stored_token_read(&ep, "extra");
    assert_eq!(stamp(&f.home_login()), before);
}

#[test]
fn verify_fix_never_touches_an_excluded_profile() {
    let (f, ep) = fixture();
    exclude(&f, &["spare"]);
    let before = stamp(&f.slot("spare"));
    let _ = run(&f, &ep, &["profile", "verify", "--fix"]);
    assert_no_request_for(&ep, "spare");
    assert_eq!(stamp(&f.slot("spare")), before);
    assert!(
        !f.root.join(".rejected-logins").exists()
            || fs::read_dir(f.root.join(".rejected-logins"))
                .unwrap()
                .next()
                .is_none(),
        "no backup made"
    );
}

// --- rotator (R4, R5) ---------------------------------------------------------

fn cycle(f: &Fixture, ep: &Endpoint) -> Output {
    run(f, ep, &["profile", "rotate"])
}

fn live(f: &Fixture) -> String {
    f.ledger().unwrap()["live"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

#[test]
fn an_excluded_live_login_is_moved_off_on_the_first_cycle_without_probe_or_refresh() {
    let (f, ep) = fixture();
    exclude(&f, &["work"]);
    let before = stamp(&f.home_login());
    let out = cycle(&f, &ep);
    let log = f.log();
    assert!(out.status.success(), "{}\nlog:\n{log}", describe(&out));

    // S1: no request of any kind with work's token, the swap's identity
    // checks included: they take work's identity from local files.
    assert_no_request_for(&ep, "work");
    // S5: the incoming target is still verified over the network.
    assert!(
        ep.requests()
            .iter()
            .any(|r| r.is_identity() && r.for_profile("spare")),
        "the target's identity is read: {:?}",
        ep.requests()
    );

    // The first cycle swaps; damping, hold and the home key do not apply.
    assert_eq!(live(&f), "spare", "moved to the best candidate: {log}");
    assert!(log.contains("excluded (not probed)"), "{log}");
    assert!(
        log.contains("live profile work is excluded; moving off it"),
        "{log}"
    );
    // The fixture's `~/.claude.json` holds a key, so the home-key ALERT of
    // issue #1804 is logged; no other ALERT is.
    assert!(
        !log.lines()
            .any(|l| l.contains("ALERT") && !l.contains("ALERT: home_key")),
        "{log}"
    );
    // work's login is back in its own folder, unchanged.
    assert_eq!(stamp(&f.slot("work")), before, "same bytes and mtime");

    // Nothing measured for work is recorded anywhere.
    let hist = fs::read_to_string(history(&f)).unwrap_or_default();
    for line in hist.lines() {
        let v: serde_json::Value = serde_json::from_str(line).unwrap();
        assert!(v["profiles"].get("work").is_none(), "{line}");
    }
    if let Ok(raw) = fs::read_to_string(usage_file(&f)) {
        assert!(!raw.contains("\"work\""), "no usage.json entry: {raw}");
    }

    // The next cycle never swaps work back in, and sends nothing for it.
    ep.clear();
    let out = cycle(&f, &ep);
    assert!(out.status.success(), "{}", describe(&out));
    assert_ne!(live(&f), "work", "{}", f.log());
    assert_no_request_for(&ep, "work");
    assert_eq!(stamp(&f.slot("work")), before);
}

#[test]
fn an_excluded_live_login_with_no_candidate_alerts_and_stays() {
    let (f, ep) = fixture();
    exclude(&f, &["work", "spare", "extra"]);
    let before = stamp(&f.home_login());
    let _ = cycle(&f, &ep);
    let log = f.log();
    assert!(
        log.contains("ALERT: live profile work is excluded; no eligible candidate"),
        "{log}"
    );
    assert_eq!(live(&f), "work", "{log}");
    assert_eq!(stamp(&f.home_login()), before, "~/.claude still holds work");
    assert!(
        !f.rotate_dir().join("journal.json").exists(),
        "no swap began"
    );
    for p in ["work", "spare", "extra"] {
        assert_no_request_for(&ep, p);
    }
    // D4: a second cycle tries again and still sends nothing.
    ep.clear();
    let _ = cycle(&f, &ep);
    assert_no_request_for(&ep, "work");
    assert_eq!(stamp(&f.home_login()), before);
}

#[test]
fn an_excluded_live_login_named_only_by_claude_json_is_not_moved_and_sends_no_request() {
    // Rule 2: the ledger has no `live`, ~/.claude.json matches work's record.
    // A match by the local account alone may be a stale file, so the login
    // is not moved into work's folder (S4): the cycle alerts and stays.
    let (f, ep) = fixture();
    exclude(&f, &["work"]);
    drop_ledger_live(&f);
    let (home, slot) = (stamp(&f.home_login()), fs::read(f.slot("work")).ok());
    let out = cycle(&f, &ep);
    let log = f.log();
    assert!(out.status.success(), "{}\nlog:\n{log}", describe(&out));
    assert_no_request_for(&ep, "work");
    assert!(
        log.contains(
            "ALERT: live profile work is excluded; not moved, as only ~/.claude.json names it"
        ),
        "{log}"
    );
    assert_eq!(live(&f), "", "nothing recorded live: {log}");
    assert_eq!(stamp(&f.home_login()), home, "~/.claude untouched");
    assert_eq!(
        fs::read(f.slot("work")).ok(),
        slot,
        "work's folder untouched"
    );
}

#[test]
fn a_session_still_on_a_moved_off_excluded_login_does_not_stall_rotation() {
    // After the move off excluded work, a session still running on work
    // writes work's account into ~/.claude.json. The login the swap put in
    // ~/.claude is unchanged since `swapped_at`, so the ledger's spare is
    // trusted: spare is measured and nothing is refused or sent for work.
    let (f, ep) = fixture();
    exclude(&f, &["work"]);
    let out = cycle(&f, &ep);
    assert!(out.status.success(), "{}", describe(&out));
    assert_eq!(live(&f), "spare", "{}", f.log());
    private_file(
        &f.home.join(".claude.json"),
        &serde_json::json!({"oauthAccount": account_json("work")}).to_string(),
    );
    ep.clear();
    let out = cycle(&f, &ep);
    let log = f.log();
    assert!(out.status.success(), "{}\nlog:\n{log}", describe(&out));
    assert_no_request_for(&ep, "work");
    assert!(
        !log.contains("not moved, as only ~/.claude.json names it"),
        "{log}"
    );
    assert!(
        ep.requests()
            .iter()
            .any(|r| r.is_usage() && r.for_profile("spare")),
        "the live login is measured: {:?}\n{log}",
        ep.requests()
    );
    let out = run(&f, &ep, &["profile", "verify"]);
    assert!(
        !text(&out.stdout).contains("live profile work"),
        "{}",
        describe(&out)
    );
    assert_no_request_for(&ep, "work");
}

#[test]
fn an_excluded_live_login_named_only_by_its_bytes_sends_no_request() {
    // Rule 3: no ledger `live`, no ~/.claude.json account, and ~/.claude
    // holds a copy of extra's credentials byte for byte.
    let (f, ep) = fixture();
    exclude(&f, &["extra"]);
    drop_ledger_live(&f);
    fs::remove_file(f.home.join(".claude.json")).unwrap();
    let bytes = fs::read(f.slot("extra")).unwrap();
    fs::remove_file(f.home_login()).unwrap();
    fs::write(f.home_login(), &bytes).unwrap();
    fs::set_permissions(f.home_login(), fs::Permissions::from_mode(0o600)).unwrap();
    let before = stamp(&f.slot("extra"));
    let _ = cycle(&f, &ep);
    assert_no_request_for(&ep, "extra");
    assert_eq!(stamp(&f.slot("extra")), before, "{}", f.log());
}

#[test]
fn a_suspected_hand_change_never_overwrites_the_excluded_folder() {
    // S4: ~/.claude.json names excluded work, but a hand change is suspected,
    // so the local match is not proof enough to copy ~/.claude into work's
    // folder. work's folder holds an older login of its own.
    let (f, ep) = fixture();
    exclude(&f, &["work"]);
    fake_login(&f.slot("work"), "work", in_an_hour());
    let t = chrono::Utc::now().timestamp() - 1200;
    private_file(
        &f.rotate_dir().join("ledger.json"),
        &serde_json::json!({"version": 1, "live": "spare", "account": "uuid-spare",
            "since": t, "swapped_at": t,
            "hand_suspect": {"profile": "work", "first_seen": t}})
        .to_string(),
    );
    let before = stamp(&f.slot("work"));
    let _ = cycle(&f, &ep);
    assert_no_request_for(&ep, "work");
    assert_eq!(stamp(&f.slot("work")), before, "{}", f.log());
}

#[test]
fn rotate_status_names_an_excluded_live_login_from_claude_json_without_a_request() {
    let (f, ep) = fixture();
    exclude(&f, &["work"]);
    drop_ledger_live(&f);
    let before = stamp(&f.home_login());
    let out = run(&f, &ep, &["profile", "rotate", "status"]);
    assert!(out.status.success(), "{}", describe(&out));
    assert_no_request_for(&ep, "work");
    assert!(
        text(&out.stdout).lines().any(|l| l == "live: work"),
        "{}",
        describe(&out)
    );
    assert_eq!(stamp(&f.home_login()), before);
}

#[test]
fn a_dry_run_sends_no_request_for_an_excluded_live_login() {
    let (f, ep) = fixture();
    exclude(&f, &["work"]);
    let before = stamp(&f.home_login());
    let out = run(&f, &ep, &["profile", "rotate", "--dry-run"]);
    assert_no_request_for(&ep, "work");
    assert_eq!(stamp(&f.home_login()), before, "{}", describe(&out));
}

#[test]
fn an_excluded_candidate_gets_no_request_and_no_write() {
    let (f, ep) = fixture();
    exclude(&f, &["spare"]);
    let before = stamp(&f.slot("spare"));
    let out = cycle(&f, &ep);
    let log = f.log();
    assert!(out.status.success(), "{}\nlog:\n{log}", describe(&out));
    assert_no_request_for(&ep, "spare");
    assert_eq!(stamp(&f.slot("spare")), before);
    // work at 90% rotates to extra, the only eligible candidate.
    assert_eq!(live(&f), "extra", "{log}");
    assert!(log.contains("skip: spare (excluded)"), "{log}");
    assert!(!log.contains("spare (no account)"), "never unbound: {log}");
}

#[test]
fn an_expired_excluded_live_login_is_not_refreshed() {
    let (f, ep) = fixture();
    fake_login(
        &f.home_login(),
        "work",
        chrono::Utc::now().timestamp_millis() - 60_000,
    );
    exclude(&f, &["work"]);
    let before = stamp(&f.home_login());
    let _ = cycle(&f, &ep);
    let log = f.log();
    assert!(
        !ep.requests().iter().any(Req::is_token),
        "no token request at all: {:?}",
        ep.requests()
    );
    assert!(
        log.contains("live profile work is excluded; token not refreshed"),
        "{log}"
    );
    assert!(
        !log.contains("expired login in ~/.claude refreshed"),
        "{log}"
    );
    assert_no_request_for(&ep, "work");
    // Either still in ~/.claude or moved to its folder; never rewritten.
    let now = if f.home_login().exists() && live(&f) == "work" {
        stamp(&f.home_login())
    } else {
        stamp(&f.slot("work"))
    };
    assert_eq!(now, before, "work's login is not rewritten");
}

#[test]
fn an_expired_excluded_live_login_named_only_by_claude_json_is_not_refreshed() {
    // The prelude refresh gate uses the same local proof, rule 2 included.
    let (f, ep) = fixture();
    fake_login(
        &f.home_login(),
        "work",
        chrono::Utc::now().timestamp_millis() - 60_000,
    );
    exclude(&f, &["work"]);
    drop_ledger_live(&f);
    let _ = cycle(&f, &ep);
    let log = f.log();
    assert!(
        !ep.requests().iter().any(Req::is_token),
        "no token request at all: {:?}\nlog:\n{log}",
        ep.requests()
    );
    assert_no_request_for(&ep, "work");
}

// --- status line, capacity summary, limit wait (R7) ---------------------------

#[test]
fn the_status_line_makes_no_request_for_an_excluded_profile() {
    let (f, ep) = fixture();
    exclude(&f, &["spare"]);
    let before = stamp(&f.slot("spare"));
    let mut c = f.cmd(&["profile", "statusline"]);
    ep.configure(&mut c);
    c.env("AMPLIHACK_CLAUDE_AUTO_SWITCH", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = c.spawn().unwrap();
    let input = serde_json::json!({
        "session_id": "s", "model": {"id": "m"},
        "rate_limits": {
            "five_hour": {"used_percentage": 34.0,
                "resets_at": chrono::Utc::now().timestamp() + 3600},
            "seven_day": {"used_percentage": 43.0,
                "resets_at": chrono::Utc::now().timestamp() + 3 * 86_400}
        }
    })
    .to_string();
    let mut pipe = child.stdin.take().unwrap();
    let writer = std::thread::spawn(move || {
        let _ = pipe.write_all(input.as_bytes());
    });
    let out = child.wait_with_output().unwrap();
    writer.join().unwrap();
    assert!(
        ep.requests().is_empty(),
        "{:?}\n{}",
        ep.requests(),
        describe(&out)
    );
    assert_eq!(stamp(&f.slot("spare")), before);
}

#[test]
fn rotate_status_capacity_line_makes_no_request_for_an_excluded_profile() {
    let (f, ep) = fixture();
    exclude(&f, &["spare"]);
    let before = stamp(&f.slot("spare"));
    let out = run(&f, &ep, &["profile", "rotate", "status"]);
    assert!(out.status.success(), "{}", describe(&out));
    assert!(
        ep.requests().is_empty(),
        "{:?}\n{}",
        ep.requests(),
        describe(&out)
    );
    assert_eq!(stamp(&f.slot("spare")), before);
}

#[test]
fn the_usage_limit_wait_makes_no_request_for_an_excluded_profile() {
    use crate::issue_1618_fixture::Fixture as WaitFixture;
    use crate::issue_1618_wait_profiles::with_profiles;
    use crate::issue_1801_capacity_wait::{rotator_running, x_is_live};
    let f: WaitFixture = with_profiles();
    let ep = Endpoint::new();
    let excl = f.run(&mut f.cmd(&["profile", "auto-switch", "exclude", "Y"]));
    assert!(excl.status.success(), "{}", describe(&excl));
    let y = f.profiles.join("Y").join(".credentials.json");
    let before = stamp(&y);
    x_is_live(&f);
    let _rotator = rotator_running(&f);
    fs::create_dir_all(f.home.join(".claude")).unwrap();
    let mut c = f.step();
    c.env_remove("CLAUDE_CONFIG_DIR").env(
        "LIMIT_MESSAGE",
        "You've hit your session limit · try again later",
    );
    ep.configure(&mut c);
    // The wait has no deadline (issue #2911): the test changes the login
    // once it is under way, so the step finishes.
    let out = f.run_with_a_login_change_in(&f.home.join(".claude"), &mut c);
    assert!(out.status.success(), "{}", describe(&out));
    assert!(
        ep.requests().is_empty(),
        "{:?}\n{}",
        ep.requests(),
        describe(&out)
    );
    assert_eq!(stamp(&y), before);
}
