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
//!
//! The later tests check the other cases: an access token with time left
//! on a login whose refresh token is past its limit is read directly under
//! every probe method, never through `claude`; a rejected refresh of a
//! working access token keeps the rejection when the read with that token
//! fails; a rejected refresh is no verdict when another writer rotated the
//! login during the POST; and a refresh that replaces the refresh token
//! without a limit drops the old limit. Those tests fix the usage clock, so
//! the access token's time left does not depend on how fast the run is.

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
/// The `profile usage` state of a login read in full.
const OK: &str = "ok";
/// The login field that records when the refresh token stops working.
const REFRESH_ENDS_AT: &str = "refreshTokenExpiresAt";
const DAY_MS: i64 = 86_400_000;

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// Gives `X`'s login an access token an hour past its expiry and, when
/// `ended_at` is set, `refreshTokenExpiresAt` at that time. The fixture's
/// tokens and every other field are kept.
fn end_login(f: &Fixture, ended_at: Option<i64>) {
    set_login(f, now_ms() - 3_600_000, ended_at);
}

/// Gives `X`'s login an access token that expires at `expires_at` and, when
/// `ended_at` is set, `refreshTokenExpiresAt` at that time.
fn set_login(f: &Fixture, expires_at: i64, ended_at: Option<i64>) {
    let mut login = read_login(f);
    let oauth = login["claudeAiOauth"].as_object_mut().unwrap();
    oauth.insert("expiresAt".into(), expires_at.into());
    if let Some(at) = ended_at {
        oauth.insert(REFRESH_ENDS_AT.into(), at.into());
    }
    write_login(f, &serde_json::to_vec(&login).unwrap());
}

fn read_login(f: &Fixture) -> serde_json::Value {
    serde_json::from_slice(&fs::read(f.slot(X)).unwrap()).unwrap()
}

fn write_login(f: &Fixture, bytes: &[u8]) {
    let path = f.slot(X);
    assert!(path.starts_with(f.tmp.path()));
    fs::write(&path, bytes).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
}

/// A different access token for `X`'s account that the fixture's usage
/// endpoint still reads as `X`: the account block its token encodes, with
/// one more field.
fn another_access_token(f: &Fixture) -> String {
    const PREFIX: &str = "fake-rotation1753-";
    let login = read_login(f);
    let token = login["claudeAiOauth"]["accessToken"].as_str().unwrap();
    let hex = token.strip_prefix(PREFIX).unwrap();
    let bytes: Vec<u8> = hex
        .as_bytes()
        .chunks_exact(2)
        .map(|b| u8::from_str_radix(std::str::from_utf8(b).unwrap(), 16).unwrap())
        .collect();
    let mut block: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    block["rotated"] = true.into();
    let hex: String = serde_json::to_vec(&block)
        .unwrap()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    format!("{PREFIX}{hex}")
}

/// The fixture with `X`'s login ended as [`end_login`] makes it, the rotate
/// ledger naming `work` live, and the recording wrapper in place of `claude`.
fn fixture(ended_at: Option<i64>) -> Fixture {
    let f = Fixture::new();
    f.assert_isolated();
    end_login(&f, ended_at);
    wrap(&f);
    f
}

/// The rotate ledger naming `work` live, and the recording wrapper in place
/// of `claude`.
fn wrap(f: &Fixture) {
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

/// `profile usage --json` on a usage clock fixed at `now` (milliseconds),
/// under the probe method `probe` (the default when `None`), with the token
/// URL `token_url`.
fn usage_at(f: &Fixture, now: i64, probe: Option<&str>, token_url: &str) -> Output {
    let mut c = f.cmd(&["profile", "usage", "--json"]);
    match probe {
        Some(p) => c.env("AMPLIHACK_PROFILE_USAGE_PROBE", p),
        None => c.env_remove("AMPLIHACK_PROFILE_USAGE_PROBE"),
    };
    c.env("AMPLIHACK_TEST_USAGE_NOW_MS", now.to_string())
        .env("AMPLIHACK_PROFILE_USAGE_TOKEN_URL", token_url);
    output_within("`amplihack profile usage --json`", &mut c)
}

/// An access token for `X`'s login that the fixture's usage endpoint
/// refuses with 401.
const REFUSED_TOKEN: &str = "refused-access-token-3854";

/// Sets `X`'s access token to `token`, keeping every other field.
fn set_access_token(f: &Fixture, token: &str) {
    let mut login = read_login(f);
    login["claudeAiOauth"]["accessToken"] = token.into();
    write_login(f, &serde_json::to_vec(&login).unwrap());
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

/// A login whose refresh token is past its limit gets no `claude` under the
/// default probe method, `auto` or `text`, whatever time its access token
/// has left (inside the refresh margin, or an hour). A `claude` would
/// refresh it with the ended refresh token once due and empty the file.
/// The row comes from the direct read with the stored token, with no
/// refresh sent: `ok` when the usage endpoint answers, an `error` row (not
/// signed out, the token may still work) when it fails with a 5xx. The usage
/// clock is fixed, so the access token's time left does not depend on how
/// fast the run is.
#[test]
fn no_probe_method_starts_claude_for_a_login_past_its_refresh_limit() {
    for probe in [None, Some("auto"), Some("text")] {
        for (access_ms, answers) in [(30_000, true), (3_600_000, true), (3_600_000, false)] {
            let case = format!("{probe:?} {access_ms} {answers}");
            let f = Fixture::new();
            f.assert_isolated();
            let now = now_ms();
            set_login(&f, now + access_ms, Some(now - DAY_MS));
            wrap(&f);
            if answers {
                f.usage_direct(X, 40, 20);
            }
            let server = Rejecting::new();
            let before = login_bytes(&f);
            let out = usage_at(&f, now, probe, &server.url());
            let row = usage_row(&f, &out);
            assert_eq!(login_bytes(&f), before, "{case}: {}", describe(&f, &out));
            assert_eq!(
                starts_for_x(&f),
                Vec::<String>::new(),
                "{case}: {}",
                describe(&f, &out)
            );
            assert_eq!(server.posts(), 0, "{case}: no refresh is sent");
            assert_eq!(row["source"], "direct", "{case}: {row}");
            if answers {
                assert_eq!(row["state"], OK, "{case}: {row}");
                assert!(row["error"].is_null(), "{case}: {row}");
            } else {
                assert_eq!(row["state"], "error", "{case}: {row}");
            }
            assert!(f.direct_usage_requests(X) > 0, "{case}");
        }
    }
}

/// The usage endpoint refuses (401) the access token of a login whose
/// refresh token is past its limit, with an hour left on the token: nothing
/// can renew it, so its row is `sign-in ended`. No refresh is sent, no
/// `claude` starts and the file is unchanged.
#[test]
fn a_refused_access_token_with_an_ended_refresh_token_is_sign_in_ended() {
    let f = Fixture::new();
    f.assert_isolated();
    let now = now_ms();
    set_login(&f, now + 3_600_000, Some(now - DAY_MS));
    set_access_token(&f, REFUSED_TOKEN);
    wrap(&f);
    let server = Rejecting::new();
    let before = login_bytes(&f);
    let out = usage_at(&f, now, None, &server.url());
    let row = usage_row(&f, &out);
    assert_eq!(login_bytes(&f), before, "{}", describe(&f, &out));
    assert_eq!(
        starts_for_x(&f),
        Vec::<String>::new(),
        "{}",
        describe(&f, &out)
    );
    assert_eq!(server.posts(), 0, "no refresh is sent");
    assert_eq!(row["source"], "direct", "{row}");
    assert_eq!(row["state"], SIGN_IN_ENDED, "{row}");
}

/// A refresh the token server rejects with 400 while the access token,
/// inside the refresh margin, has not expired: usage is read with that
/// token. The row is `ok`, the file is unchanged and no `claude` starts.
#[test]
fn a_rejected_refresh_of_an_access_token_that_still_works_reads_with_it() {
    let f = Fixture::new();
    f.assert_isolated();
    let now = now_ms();
    set_login(&f, now + 30_000, None);
    wrap(&f);
    f.usage_direct(X, 40, 20);
    let server = Rejecting::new();
    let before = login_bytes(&f);
    let out = usage_at(&f, now, None, &server.url());
    let row = usage_row(&f, &out);
    assert_eq!(login_bytes(&f), before, "{}", describe(&f, &out));
    assert_eq!(
        starts_for_x(&f),
        Vec::<String>::new(),
        "{}",
        describe(&f, &out)
    );
    assert_eq!(row["state"], OK, "{row}");
    assert!(row["error"].is_null(), "{row}");
    assert!(server.posts() > 0, "the refresh reached the token URL");
}

/// A refresh the token server rejects with 400 while the access token,
/// inside the refresh margin, has not expired, and the read with that token
/// then fails: with a 5xx the row is a direct `error`, and with a 401 the
/// login is signed out with the rejection. Either way no `claude` starts
/// (it would send the same refresh token and empty the file) and the file
/// is unchanged.
#[test]
fn a_rejected_refresh_then_a_failed_read_with_the_working_token_starts_no_claude() {
    for refused in [false, true] {
        let f = Fixture::new();
        f.assert_isolated();
        let now = now_ms();
        set_login(&f, now + 30_000, None);
        if refused {
            set_access_token(&f, REFUSED_TOKEN);
        }
        wrap(&f);
        let server = Rejecting::new();
        let before = login_bytes(&f);
        let out = usage_at(&f, now, None, &server.url());
        let row = usage_row(&f, &out);
        assert_eq!(login_bytes(&f), before, "{refused}: {}", describe(&f, &out));
        assert_eq!(
            starts_for_x(&f),
            Vec::<String>::new(),
            "{refused}: {}",
            describe(&f, &out)
        );
        assert_eq!(server.posts(), 1, "{refused}: {}", describe(&f, &out));
        assert_eq!(row["source"], "direct", "{refused}: {row}");
        let want = if refused { NOT_LOGGED_IN } else { "error" };
        assert_eq!(row["state"], want, "{refused}: {row}");
    }
}

/// A refresh the token server rejects with 400 or 401 while another writer
/// put a new access token in the login file is no verdict on the login: the
/// file is read again and the usage read with the newer token. The file
/// keeps the other writer's bytes and no `claude` starts for it.
#[test]
fn a_rejected_refresh_reads_with_a_token_another_writer_put_there_meanwhile() {
    for code in [400, 401] {
        let f = fixture(None);
        f.usage_direct(X, 40, 20);
        let mut rotated = read_login(&f);
        let oauth = rotated["claudeAiOauth"].as_object_mut().unwrap();
        oauth.insert("accessToken".into(), another_access_token(&f).into());
        oauth.insert("expiresAt".into(), (now_ms() + 3_600_000).into());
        let rotated = serde_json::to_vec(&rotated).unwrap();
        let server = Rejecting::rotating(code, f.slot(X), rotated.clone());
        let out = run(&f, &["profile", "usage", "--json"], Some(&server.url()));
        let row = usage_row(&f, &out);
        assert_eq!(server.posts(), 1, "{code}: {}", describe(&f, &out));
        assert_eq!(fs::read(f.slot(X)).unwrap(), rotated, "{code}");
        assert_eq!(starts_for_x(&f), Vec::<String>::new(), "{code}");
        assert_eq!(row["state"], OK, "{code}: {row}");
        assert_eq!(row["source"], "direct", "{code}: {row}");
    }
}

/// A refresh whose answer replaces the refresh token and gives no
/// `refresh_token_expires_in` removes the old `refreshTokenExpiresAt`, which
/// belonged to the replaced token. An answer that gives one records it.
#[test]
fn a_refresh_that_replaces_the_refresh_token_replaces_its_limit() {
    for lifetime in [None, Some(86_400_i64)] {
        let f = fixture(Some(now_ms() + DAY_MS / 2));
        f.usage_direct(X, 40, 20);
        let mut answer = serde_json::json!({
            "access_token": another_access_token(&f),
            "refresh_token": "SENTINEL-TOKEN-replaced",
            "expires_in": 3600,
            "token_type": "Bearer"
        });
        if let Some(secs) = lifetime {
            answer["refresh_token_expires_in"] = secs.into();
        }
        let server = Rejecting::granting(answer.to_string());
        let before = now_ms();
        let out = run(&f, &["profile", "usage", "--json"], Some(&server.url()));
        let row = usage_row(&f, &out);
        assert_eq!(server.posts(), 1, "{lifetime:?}: {}", describe(&f, &out));
        assert_eq!(row["state"], OK, "{lifetime:?}: {row}");
        assert_eq!(starts_for_x(&f), Vec::<String>::new(), "{lifetime:?}");
        let login = read_login(&f);
        let oauth = &login["claudeAiOauth"];
        assert_eq!(oauth["refreshToken"], "SENTINEL-TOKEN-replaced");
        match lifetime {
            None => assert!(oauth.get(REFRESH_ENDS_AT).is_none(), "{oauth}"),
            Some(secs) => {
                let ends = oauth[REFRESH_ENDS_AT].as_i64().unwrap();
                assert!(ends >= before + secs * 1000, "{ends}");
                assert!(ends <= now_ms() + secs * 1000, "{ends}");
            }
        }
    }
}

// --- the spend probe and the rotate cycle's call checks ---------------------

/// The starts the wrapper logged for `X`'s folder that ran `claude -p`.
fn calls_for_x(f: &Fixture) -> Vec<String> {
    starts_for_x(f)
        .into_iter()
        .filter(|l| l.split(' ').any(|a| a == "-p"))
        .collect()
}

/// `X`'s usage endpoint answers with room in both windows and usage
/// credits on, so `--spend` asks `claude` for its spend.
fn credits_on(f: &Fixture) {
    let at = (chrono::Utc::now() + chrono::Duration::hours(3)).to_rfc3339();
    let body = serde_json::json!({
        "five_hour": {"utilization": 40, "resets_at": at},
        "seven_day": {"utilization": 20, "resets_at": at},
        "extra_usage": {"is_enabled": true}
    });
    let email = crate::support::profile_rotate::email(X);
    fs::write(
        f.canned.join(format!("{email}.direct.json")),
        body.to_string(),
    )
    .unwrap();
}

/// `profile usage --json --spend` asks no `claude` for the spend of a
/// credits-on login whose refresh token is past its limit, with an hour left
/// on its access token: the file is unchanged and no `claude` starts for
/// it. The same login with no recorded limit gets its spend probe, so the
/// wrapper is shown to start for `X`'s folder when the probe runs.
#[test]
fn the_spend_probe_starts_no_claude_for_a_login_past_its_refresh_limit() {
    for ended in [true, false] {
        let f = Fixture::new();
        f.assert_isolated();
        let now = now_ms();
        set_login(&f, now + 3_600_000, ended.then_some(now - DAY_MS));
        wrap(&f);
        credits_on(&f);
        let server = Rejecting::new();
        let before = login_bytes(&f);
        let mut c = f.cmd(&["profile", "usage", "--json", "--spend", X]);
        c.env_remove("AMPLIHACK_PROFILE_USAGE_PROBE")
            .env("AMPLIHACK_TEST_USAGE_NOW_MS", now.to_string())
            .env("AMPLIHACK_PROFILE_USAGE_TOKEN_URL", server.url());
        let out = output_within("`amplihack profile usage --json --spend`", &mut c);
        let row = usage_row(&f, &out);
        assert_eq!(row["source"], "direct", "{ended}: {row}");
        assert_eq!(server.posts(), 0, "{ended}: no refresh is sent");
        if ended {
            assert_eq!(login_bytes(&f), before, "{}", describe(&f, &out));
            assert_eq!(
                starts_for_x(&f),
                Vec::<String>::new(),
                "{}",
                describe(&f, &out)
            );
        } else {
            assert_ne!(
                starts_for_x(&f),
                Vec::<String>::new(),
                "the spend probe starts the wrapper: {}",
                describe(&f, &out)
            );
        }
    }
}

/// Marks `X` as a credit login with a standing week block a step wrote, so
/// each rotate cycle makes the accepted-call check on it.
fn x_is_a_blocked_credit_login(f: &Fixture) {
    let out = run(f, &["profile", "overflow", "add", X], None);
    assert!(out.status.success(), "{}", describe(f, &out));
    let path = f.rotate_dir().join("ledger.json");
    let mut ledger = f.ledger().unwrap();
    let t = chrono::Utc::now().timestamp();
    ledger["overflow_blocked"] = serde_json::json!({
        X: {"at": t - 600, "until": t + 3 * 86_400, "reason": "spend_limit", "kind": "week_limit"}
    });
    assert!(path.starts_with(f.tmp.path()));
    fs::write(&path, ledger.to_string()).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
}

/// A rotate cycle makes no accepted-call check, and starts no `claude` at
/// all, for a credit login with a standing block whose refresh token is past
/// its limit, whether its access token has expired or has an hour left. The
/// file is unchanged. The same login with no recorded limit gets its call
/// (`claude -p` in its folder), so the cycle is shown to reach the check.
#[test]
fn a_rotate_cycle_calls_no_blocked_credit_login_past_its_refresh_limit() {
    for (access_ms, ended) in [(-3_600_000, true), (3_600_000, true), (3_600_000, false)] {
        let case = format!("{access_ms} {ended}");
        let f = Fixture::new();
        f.assert_isolated();
        let now = now_ms();
        set_login(&f, now + access_ms, ended.then_some(now - DAY_MS));
        wrap(&f);
        f.usage_direct(X, 40, 20);
        x_is_a_blocked_credit_login(&f);
        let before = login_bytes(&f);
        let out = run(&f, &["profile", "rotate"], None);
        assert!(out.status.success(), "{case}: {}", describe(&f, &out));
        if ended {
            assert_eq!(login_bytes(&f), before, "{case}: {}", describe(&f, &out));
            assert_eq!(
                starts_for_x(&f),
                Vec::<String>::new(),
                "{case}: {}",
                describe(&f, &out)
            );
        } else {
            assert_ne!(
                calls_for_x(&f),
                Vec::<String>::new(),
                "{case}: the call check starts the wrapper: {}",
                describe(&f, &out)
            );
        }
    }
}

// --- a loopback token URL ---------------------------------------------------

/// What the loopback token URL does with a refresh.
#[derive(Clone)]
enum Answer {
    /// Rejects it with 400.
    Reject400,
    /// Writes `bytes` to `path`, as another writer would during the POST,
    /// then rejects it with `code`.
    Rotate {
        code: u16,
        path: std::path::PathBuf,
        bytes: Vec<u8>,
    },
    /// Grants it with this JSON body.
    Grant(String),
}

struct Rejecting {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    posts: Arc<AtomicUsize>,
    thread: Option<JoinHandle<()>>,
}

impl Rejecting {
    fn new() -> Self {
        Self::answering(Answer::Reject400)
    }

    fn rotating(code: u16, path: std::path::PathBuf, bytes: Vec<u8>) -> Self {
        Self::answering(Answer::Rotate { code, path, bytes })
    }

    fn granting(body: String) -> Self {
        Self::answering(Answer::Grant(body))
    }

    fn answering(answer: Answer) -> Self {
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
                    answer_refresh(s, &counting, &answer);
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

fn answer_refresh(mut stream: TcpStream, posts: &AtomicUsize, answer: &Answer) {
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
    let post = first.starts_with("POST ");
    if post {
        posts.fetch_add(1, Ordering::SeqCst);
    }
    let rejected = r#"{"error":"invalid_grant"}"#;
    let (status, body) = match answer {
        Answer::Reject400 => ("400 Bad Request", rejected),
        Answer::Rotate { code, path, bytes } => {
            if post {
                fs::write(path, bytes).unwrap();
            }
            if *code == 401 {
                ("401 Unauthorized", rejected)
            } else {
                ("400 Bad Request", rejected)
            }
        }
        Answer::Grant(body) => ("200 OK", body.as_str()),
    };
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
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
