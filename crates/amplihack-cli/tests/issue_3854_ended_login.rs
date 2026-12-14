//! Issue #3854: a read of a login whose sign-in has ended leaves its login
//! file byte for byte as it was and starts no `claude` for it.
//!
//! Each test runs the real binary on the rotate `Fixture` (private HOME and
//! profile root, asserted isolated) in the default probe mode. `spare`'s
//! login has an access token past its `expiresAt`. A wrapper `claude` over
//! the fixture's fake logs every start (`CLAUDE_CONFIG_DIR` and argv) and,
//! when started for `spare`'s folder, rewrites `spare`'s login with empty
//! tokens and `expiresAt` 0, as a `claude` whose own refresh failed would.
//! The fixture's token URL answers every refresh with 401; one test uses its
//! own loopback token URL that answers 400.
//!
//! On a build that falls back to `claude` for such a login the wrapper is
//! started for `spare`'s folder and the file changes, and these tests fail.

#![cfg(target_os = "linux")]

use crate::support::exec_stub::{copy_executable, write_executable};
use crate::support::profile_rotate::{Fixture, text};
use crate::support::wait::output_within;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::process::Output;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread::JoinHandle;

/// The login whose sign-in has ended.
const X: &str = "spare";
/// The skip label of the rotate log.
const NEEDS_SIGN_IN: &str = "needs sign-in";
/// The `profile usage` state of an ended login.
const SIGN_IN_ENDED: &str = "sign-in ended";
/// The `profile usage` state of a login with nothing usable.
const NOT_LOGGED_IN: &str = "not_logged_in";
const DAY_MS: i64 = 86_400_000;

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// Gives `X`'s login an access token an hour past its expiry and, when
/// `ended_at` is set, `refreshTokenExpiresAt` at that time. The fixture's
/// tokens and every other field are kept.
fn end_login(f: &Fixture, ended_at: Option<i64>) {
    let path = f.slot(X);
    assert!(path.starts_with(f.tmp.path()));
    let mut login: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let oauth = login["claudeAiOauth"].as_object_mut().unwrap();
    oauth.insert("expiresAt".into(), (now_ms() - 3_600_000).into());
    if let Some(at) = ended_at {
        oauth.insert("refreshTokenExpiresAt".into(), at.into());
    }
    fs::write(&path, serde_json::to_vec(&login).unwrap()).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
}

/// The fixture with `X`'s login ended as [`end_login`] makes it, the rotate
/// ledger naming `work` live, and the recording wrapper in place of `claude`.
fn fixture(ended_at: Option<i64>) -> Fixture {
    let f = Fixture::new();
    f.assert_isolated();
    end_login(&f, ended_at);
    let state = f.root.join(".auto-switch.d");
    for dir in [state.clone(), state.join("rotate")] {
        fs::create_dir_all(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let t = chrono::Utc::now().timestamp() - 1200;
    let ledger = f.rotate_dir().join("ledger.json");
    fs::write(
        &ledger,
        serde_json::json!({"version": 1, "live": "work", "account": "uuid-work",
            "since": t, "swapped_at": t})
        .to_string(),
    )
    .unwrap();
    fs::set_permissions(&ledger, fs::Permissions::from_mode(0o600)).unwrap();
    let fake = f.tools.join("claude");
    copy_executable(&fake, &f.tools.join("claude.real"));
    write_executable(
        &fake,
        format!(
            "#!/bin/sh\n\
             printf '%s %s\\n' \"${{CLAUDE_CONFIG_DIR-<unset>}}\" \"$*\" >> \"$RECORD_DIR/claude-starts\"\n\
             if [ \"${{CLAUDE_CONFIG_DIR-}}\" = '{dir}' ]; then\n\
             printf '%s' '{{\"claudeAiOauth\":{{\"accessToken\":\"\",\"refreshToken\":\"\",\"expiresAt\":0}}}}' \
             > '{dir}/.credentials.json'\n\
             fi\n\
             exec \"$(dirname \"$0\")/claude.real\" \"$@\"\n",
            dir = f.root.join(X).display()
        ),
        0o755,
    );
    f
}

/// The length and sha256 of `X`'s login file.
fn login_bytes(f: &Fixture) -> (usize, String) {
    use sha2::{Digest, Sha256};
    let bytes = fs::read(f.slot(X)).unwrap();
    let digest = Sha256::digest(&bytes);
    let hex = digest.iter().map(|b| format!("{b:02x}")).collect();
    (bytes.len(), hex)
}

/// Every start the wrapper logged for `X`'s folder.
fn starts_for_x(f: &Fixture) -> Vec<String> {
    let dir = f.root.join(X).display().to_string();
    fs::read_to_string(f.records.join("claude-starts"))
        .unwrap_or_default()
        .lines()
        .filter(|l| l.split(' ').next() == Some(dir.as_str()))
        .map(str::to_string)
        .collect()
}

fn run(f: &Fixture, args: &[&str], token_url: Option<&str>) -> Output {
    let mut c = f.cmd(args);
    c.env_remove("AMPLIHACK_PROFILE_USAGE_PROBE");
    if let Some(url) = token_url {
        c.env("AMPLIHACK_PROFILE_USAGE_TOKEN_URL", url);
    }
    output_within(&format!("`amplihack {}`", args.join(" ")), &mut c)
}

fn describe(f: &Fixture, out: &Output) -> String {
    format!(
        "status {}\nstdout:\n{}\nstderr:\n{}\nstarts:\n{}\nlog:\n{}",
        out.status,
        text(&out.stdout),
        text(&out.stderr),
        fs::read_to_string(f.records.join("claude-starts")).unwrap_or_default(),
        f.log()
    )
}

fn usage_row(f: &Fixture, out: &Output) -> serde_json::Value {
    assert!(out.status.success(), "{}", describe(f, out));
    let rows: serde_json::Value =
        serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{e}: {}", describe(f, out)));
    rows.as_array()
        .unwrap_or_else(|| panic!("not an array: {rows}"))
        .iter()
        .find(|r| r["profile"] == X)
        .unwrap_or_else(|| panic!("no row for {X}: {rows}"))
        .clone()
}

/// `profile usage --json` leaves `X`'s login file as it was and starts no
/// `claude` for it. Gives `X`'s row.
fn usage_keeps_the_login(f: &Fixture, token_url: Option<&str>) -> serde_json::Value {
    let before = login_bytes(f);
    let out = run(f, &["profile", "usage", "--json"], token_url);
    let row = usage_row(f, &out);
    assert_eq!(login_bytes(f), before, "{}", describe(f, &out));
    assert_eq!(
        starts_for_x(f),
        Vec::<String>::new(),
        "{}",
        describe(f, &out)
    );
    assert_eq!(row["source"], "direct", "{row}");
    row
}

#[test]
fn profile_usage_leaves_an_ended_login_as_it_was_and_starts_no_claude_for_it() {
    let f = fixture(Some(now_ms() - DAY_MS));
    let row = usage_keeps_the_login(&f, None);
    assert_eq!(row["state"], SIGN_IN_ENDED, "{row}");
    assert!(row["error"].is_null(), "{row}");
}

#[test]
fn a_rotate_cycle_skips_an_ended_login_as_needs_sign_in_and_leaves_it_as_it_was() {
    let f = fixture(Some(now_ms() - DAY_MS));
    let before = login_bytes(&f);
    let out = run(&f, &["profile", "rotate"], None);
    assert!(out.status.success(), "{}", describe(&f, &out));
    assert_eq!(login_bytes(&f), before, "{}", describe(&f, &out));
    assert_eq!(
        starts_for_x(&f),
        Vec::<String>::new(),
        "{}",
        describe(&f, &out)
    );
    let log = f.log();
    assert!(
        log.lines()
            .any(|l| l.contains(X) && l.contains(NEEDS_SIGN_IN)),
        "{}",
        describe(&f, &out)
    );
    let live = f.ledger().unwrap()["live"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert_ne!(live, X, "{}", describe(&f, &out));
}

#[test]
fn a_refresh_the_token_server_rejects_with_401_leaves_the_login_as_it_was() {
    let f = fixture(None);
    let row = usage_keeps_the_login(&f, None);
    assert_eq!(row["state"], NOT_LOGGED_IN, "{row}");
}

#[test]
fn a_refresh_the_token_server_rejects_with_400_leaves_the_login_as_it_was() {
    let f = fixture(None);
    let server = Rejecting::new();
    let row = usage_keeps_the_login(&f, Some(&server.url()));
    assert_eq!(row["state"], NOT_LOGGED_IN, "{row}");
    assert!(server.posts() > 0, "the refresh reached the token URL");
}

// --- a token URL that rejects every refresh with 400 ------------------------

struct Rejecting {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    posts: Arc<AtomicUsize>,
    thread: Option<JoinHandle<()>>,
}

impl Rejecting {
    fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let posts = Arc::new(AtomicUsize::new(0));
        let (stopping, counting) = (Arc::clone(&stop), Arc::clone(&posts));
        let thread = std::thread::spawn(move || {
            for stream in listener.incoming() {
                if stopping.load(Ordering::SeqCst) {
                    break;
                }
                if let Ok(s) = stream {
                    answer_400(s, &counting);
                }
            }
        });
        Self {
            addr,
            stop,
            posts,
            thread: Some(thread),
        }
    }

    fn url(&self) -> String {
        format!("http://{}/v1/oauth/token", self.addr)
    }

    fn posts(&self) -> usize {
        self.posts.load(Ordering::SeqCst)
    }
}

fn answer_400(mut stream: TcpStream, posts: &AtomicUsize) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut first = String::new();
    if reader.read_line(&mut first).unwrap_or(0) == 0 {
        return;
    }
    let mut length = 0usize;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
            break;
        }
        if let Some((k, v)) = line.split_once(':')
            && k.trim().eq_ignore_ascii_case("content-length")
        {
            length = v.trim().parse().unwrap_or(0);
        }
    }
    if (1..=65536).contains(&length) {
        let mut body = vec![0; length];
        let _ = reader.read_exact(&mut body);
    }
    if first.starts_with("POST ") {
        posts.fetch_add(1, Ordering::SeqCst);
    }
    let body = r#"{"error":"invalid_grant"}"#;
    let _ = write!(
        stream,
        "HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
         Connection: close\r\n\r\n{body}",
        body.len()
    );
}

impl Drop for Rejecting {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(self.addr);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}
