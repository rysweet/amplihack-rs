//! Issue #3750: each login's sign-in end time, read from a stand-in
//! `claude auth status` in a temporary folder, with a private home and
//! profile root. Nothing here reads a real login, profile root or tool.

use super::name::ProfileName;
use super::sign_in_end::{
    Cause, Claude, Place, Reader, SignInEnd, cache_path, parse_end, read_all, timeout, utc,
};
use super::store::ProfileStore;
use super::tests_usage_cmd::row;
use super::usage_cmd::{ErrorReason, read_sign_in_ends, render_json, sign_in_end_block};
use super::usage_parse::{UsageReport, UsageState};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

/// A token value the stand-in prints; it must never be shown or kept.
pub(crate) const SENTINEL: &str = "SENTINEL-TOKEN-3750-never-shown";
/// The end time the stand-in reports by default, and how it is shown. It
/// lies far ahead of the clock: an end already past is shown with
/// `(sign-in ended)` beside it, which the tests here do not expect.
pub(crate) const END: &str = "2099-12-13T09:00:00Z";

/// A shell stand-in for `claude` in its own temporary folder. For each
/// login it counts its runs and records its arguments, by the folder name
/// in `CLAUDE_CONFIG_DIR`, or `live` when that is unset. It prints
/// `answer.<who>`, or exits with the status in `exit.<who>`. With
/// [`StandIn::check_lock`], each run records whether another process could
/// take that lock file while it ran, waiting up to 5 seconds: a child
/// another test thread forked may hold a copy of the descriptor until it
/// starts its program, while a caller that holds the lock across the run
/// waits for this run, so it is still `held` after the 5 seconds.
pub(crate) struct StandIn {
    _tmp: tempfile::TempDir,
    dir: PathBuf,
    bin: PathBuf,
}

impl StandIn {
    pub(crate) fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().to_path_buf();
        let bin = dir.join("claude");
        let d = crate::test_support::sh_quote(&dir.to_string_lossy());
        let body = format!(
            r#"#!/bin/sh
D={d}
case "$1" in --version) echo '2.1.319 (Claude Code)'; exit 0 ;; esac
if [ -n "$CLAUDE_CONFIG_DIR" ]; then p=$(basename "$CLAUDE_CONFIG_DIR"); else p=live; fi
printf '%s\n' "$*" >> "$D/args.$p"
n=$(cat "$D/count.$p" 2>/dev/null || echo 0)
echo $((n + 1)) > "$D/count.$p"
if [ -f "$D/lock" ]; then
  if ! command -v flock >/dev/null 2>&1; then echo no-flock >> "$D/lock.$p"
  elif flock -w 5 -x "$(cat "$D/lock")" true; then echo free >> "$D/lock.$p"; else echo held >> "$D/lock.$p"; fi
fi
if [ -f "$D/replace.$p" ]; then mv "$D/replacement.$p" "$(cat "$D/replace.$p")"; fi
[ -f "$D/diagnostic.$p" ] && cat "$D/diagnostic.$p" >&2
[ -f "$D/answer.$p" ] && cat "$D/answer.$p"
[ -f "$D/exit.$p" ] && exit "$(cat "$D/exit.$p")"
exit 0
"#
        );
        crate::test_support::write_executable(&bin, &body);
        Self {
            _tmp: tmp,
            dir,
            bin,
        }
    }

    pub(crate) fn claude(&self) -> Claude {
        Claude::At(self.bin.clone())
    }

    /// `who` reports `end`, beside a token that must not be shown.
    pub(crate) fn answer(&self, who: &str, end: &str) {
        let body = serde_json::json!({
            "loggedIn": true,
            "authMethod": "claude.ai",
            "accessToken": SENTINEL,
            "loginExpiresAt": end,
        });
        fs::write(self.dir.join(format!("answer.{who}")), body.to_string()).unwrap();
    }

    pub(crate) fn raw(&self, who: &str, text: &str) {
        fs::write(self.dir.join(format!("answer.{who}")), text).unwrap();
    }

    pub(crate) fn fail(&self, who: &str) {
        fs::write(self.dir.join(format!("exit.{who}")), "3").unwrap();
    }

    fn diagnostic(&self, who: &str, text: &str) {
        fs::write(self.dir.join(format!("diagnostic.{who}")), text).unwrap();
    }

    /// Replace a synthetic login while auth status runs, after its marker
    /// was taken, to exercise revalidation of the returned end time.
    pub(crate) fn replace_login(&self, who: &str, file: &Path) {
        private(&self.dir.join(format!("replacement.{who}")), &login_body());
        fs::write(
            self.dir.join(format!("replace.{who}")),
            file.as_os_str().as_encoded_bytes(),
        )
        .unwrap();
    }

    /// Each run tries `flock -w 5` on `lock` and records `free` or `held`,
    /// or `no-flock` when `flock(1)` is not on its path.
    ///
    /// # Panics
    ///
    /// When `flock(1)` cannot be run, so a test that checks the lock fails
    /// rather than passing without the check.
    pub(crate) fn check_lock(&self, lock: &Path) {
        let flock = std::process::Command::new("flock")
            .arg("--version")
            .output();
        assert!(
            flock.is_ok(),
            "flock(1) is required to check the rotate lock from the stand-in `claude` \
             (util-linux): {flock:?}"
        );
        fs::write(self.dir.join("lock"), lock.to_string_lossy().as_bytes()).unwrap();
    }

    /// What each run of `who` found the lock file to be: `free` or `held`.
    pub(crate) fn lock_seen(&self, who: &str) -> Vec<String> {
        fs::read_to_string(self.dir.join(format!("lock.{who}")))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }

    pub(crate) fn count(&self, who: &str) -> usize {
        fs::read_to_string(self.dir.join(format!("count.{who}")))
            .map_or(0, |s| s.trim().parse().unwrap())
    }

    pub(crate) fn args(&self, who: &str) -> Vec<String> {
        fs::read_to_string(self.dir.join(format!("args.{who}")))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }
}

/// A private home with a live login, and a private root with `alpha`,
/// `beta` and `gamma`, each with a login file.
struct Fixture {
    _tmp: tempfile::TempDir,
    home: PathBuf,
    store: ProfileStore,
}

fn private(path: &Path, body: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, body).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
}

fn login_body() -> String {
    serde_json::json!({"claudeAiOauth": {"accessToken": SENTINEL, "expiresAt": 1}}).to_string()
}

fn fixture() -> Fixture {
    let tmp = tempfile::tempdir().unwrap();
    fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let home = tmp.path().join("home");
    let root = tmp.path().join("root");
    let store = ProfileStore::new(root.clone());
    for p in ["alpha", "beta", "gamma"] {
        store.add(&n(p)).unwrap();
        private(&root.join(p).join(".credentials.json"), &login_body());
    }
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
    private(&home.join(".claude/.credentials.json"), &login_body());
    Fixture {
        _tmp: tmp,
        home,
        store,
    }
}

fn n(s: &str) -> ProfileName {
    ProfileName::parse(s).unwrap()
}

fn end_of(f: &Fixture, s: &StandIn, name: &str, place: Place) -> Option<i64> {
    let mut r = Reader::new(&f.store, &f.home, s.claude(), timeout());
    let end = r.end(&n(name), place);
    r.save().unwrap();
    end.end
}

fn epoch(t: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(t).unwrap().timestamp()
}

#[test]
fn the_end_time_is_read_in_each_form_and_only_from_login_expires_at() {
    let at = epoch(END);
    assert_eq!(
        parse_end(&format!(r#"{{"loginExpiresAt":"{END}"}}"#)),
        Some(at)
    );
    let offset = r#"{"loginExpiresAt":"2099-12-13T10:00:00+01:00"}"#;
    assert_eq!(parse_end(offset), Some(at));
    assert_eq!(
        parse_end(&format!(r#"{{"loginExpiresAt":{at}}}"#)),
        Some(at)
    );
    let ms = at * 1000 + 999;
    assert_eq!(
        parse_end(&format!(r#"{{"loginExpiresAt":{ms}}}"#)),
        Some(at)
    );
    // `expiresAt` is the access token's expiry, never the sign-in end.
    assert_eq!(parse_end(&format!(r#"{{"expiresAt":{at}}}"#)), None);
    assert_eq!(parse_end(r#"{"loginExpiresAt":"soon"}"#), None);
    assert_eq!(parse_end(r#"{"loginExpiresAt":1.5}"#), None);
    assert_eq!(parse_end("Logged in. Sign-in ends tomorrow."), None);
    assert_eq!(utc(Some(at)), END);
    assert_eq!(utc(None), "unknown");
}

#[test]
fn a_parked_and_a_live_login_are_each_read_by_auth_status_for_their_folder() {
    let (f, s) = (fixture(), StandIn::new());
    s.answer("alpha", END);
    s.answer("live", "2026-12-20T00:00:00Z");
    assert_eq!(end_of(&f, &s, "alpha", Place::Parked), Some(epoch(END)));
    let live = end_of(&f, &s, "gamma", Place::Live);
    assert_eq!(live, Some(epoch("2026-12-20T00:00:00Z")));
    assert_eq!(s.args("alpha"), ["auth status"], "no other argument");
    assert_eq!(s.args("live"), ["auth status"]);
    assert_eq!(s.count("gamma"), 0, "the live login is read in ~/.claude");
}

#[test]
fn claude_runs_once_for_each_change_of_the_login_file() {
    let (f, s) = (fixture(), StandIn::new());
    s.answer("alpha", END);
    assert_eq!(end_of(&f, &s, "alpha", Place::Parked), Some(epoch(END)));
    assert_eq!(s.count("alpha"), 1);
    // A later reader, as a later command or cycle is, reads the cache.
    assert_eq!(end_of(&f, &s, "alpha", Place::Parked), Some(epoch(END)));
    assert_eq!(s.count("alpha"), 1, "an unchanged file runs nothing");
    s.answer("alpha", "2027-01-05T00:00:00Z");
    let file = f.store.root().join("alpha/.credentials.json");
    private(&file, &format!("{} ", login_body()));
    let again = end_of(&f, &s, "alpha", Place::Parked);
    assert_eq!(again, Some(epoch("2027-01-05T00:00:00Z")));
    assert_eq!(s.count("alpha"), 2, "a changed file runs it once more");
    assert_eq!(end_of(&f, &s, "alpha", Place::Parked), again);
    assert_eq!(s.count("alpha"), 2);
}

#[test]
fn an_answer_with_no_end_time_is_kept_as_unknown_until_the_file_changes() {
    let (f, s) = (fixture(), StandIn::new());
    s.raw("beta", "not json");
    for _ in 0..2 {
        assert_eq!(end_of(&f, &s, "beta", Place::Parked), None);
    }
    assert_eq!(s.count("beta"), 1, "kept with its cause, no second run");
    let cache = fs::read_to_string(cache_path(f.store.root())).unwrap();
    assert!(
        cache.contains("\"beta\""),
        "the unknown answer is kept: {cache}"
    );
}

#[test]
fn a_failing_claude_runs_once_for_each_change_of_the_login_file() {
    let (f, s) = (fixture(), StandIn::new());
    s.answer("alpha", END);
    s.fail("alpha");
    let logins = [(n("alpha"), Place::Parked)];
    // Each call is one cycle's read.
    let cycle = || read_all(&f.store, &f.home, &s.claude(), &logins, 2, false).0[0];
    let failed = SignInEnd {
        end: None,
        cause: Some(Cause::Exited),
    };
    for _ in 0..3 {
        assert_eq!(cycle(), failed);
    }
    assert_eq!(s.count("alpha"), 1, "a kept failure is not run again");
    let cache = fs::read_to_string(cache_path(f.store.root())).unwrap();
    assert!(cache.contains("\"exited\""), "the cause is kept: {cache}");
    // The cache-only views show the cause and start nothing.
    let mut view = Reader::new(&f.store, &f.home, Claude::CacheOnly, timeout());
    let shown = view.end(&n("alpha"), Place::Parked);
    assert_eq!(shown, failed);
    assert_eq!(shown.text(), "unknown (claude auth status exited non-zero)");
    // A changed login file is read once more, and claude now answers.
    fs::remove_file(s.dir.join("exit.alpha")).unwrap();
    let file = f.store.root().join("alpha/.credentials.json");
    private(&file, &format!("{} ", login_body()));
    assert_eq!(cycle().end, Some(epoch(END)));
    assert_eq!(cycle().end, Some(epoch(END)));
    assert_eq!(s.count("alpha"), 2, "once for the changed file");
}

#[test]
fn issue_3808_auth_status_nonzero_has_only_fixed_bounded_diagnostics() {
    for (stdout, stderr, cause, explanation) in [
        (
            "",
            "Not logged in",
            Cause::ExitedNotSignedIn,
            "not signed in",
        ),
        (
            r#"{"loggedIn":false}"#,
            "",
            Cause::ExitedNotSignedIn,
            "not signed in",
        ),
        (
            "",
            "Login has expired",
            Cause::ExitedExpired,
            "sign-in expired",
        ),
        (
            "",
            "Permission denied",
            Cause::ExitedPermission,
            "permission denied",
        ),
        (
            "",
            "fetch failed",
            Cause::ExitedConnection,
            "connection failed",
        ),
    ] {
        let (f, s) = (fixture(), StandIn::new());
        s.fail("alpha");
        s.raw("alpha", stdout);
        // Control sequences, credentials and a large stream must never be
        // copied into the cache, text view or machine-readable cause.
        s.diagnostic(
            "alpha",
            &format!("{stderr}\n\u{1b}[31m{SENTINEL}{}", "x".repeat(100_000)),
        );
        let mut r = Reader::new(&f.store, &f.home, s.claude(), timeout());
        let end = r.end(&n("alpha"), Place::Parked);
        assert_eq!(end.end, None, "nonzero output never supplies an end");
        assert_eq!(end.cause, Some(cause));
        assert!(end.text().contains(explanation), "{}", end.text());
        r.save().unwrap();
        let cache = fs::read_to_string(cache_path(f.store.root())).unwrap();
        assert!(!cache.contains(SENTINEL));
        assert!(!cache.contains("31m"));
        assert!(cache.len() < 4096);
        let mut cached = Reader::new(&f.store, &f.home, Claude::CacheOnly, timeout());
        assert_eq!(cached.end(&n("alpha"), Place::Parked), end);
        assert_eq!(s.count("alpha"), 1);
    }
}

#[test]
fn issue_3808_auth_status_cache_remains_readable_by_older_rotators() {
    // The version-one reader's enum is deliberately frozen. Unknown causes
    // reject the whole file, including unrelated known end times.
    #[derive(Debug, PartialEq, serde::Deserialize)]
    #[serde(rename_all = "snake_case")]
    enum OldCause {
        NotFound,
        NotBuilt,
        NotRun,
        Exited,
        TimedOut,
        Unparsed,
    }
    #[derive(serde::Deserialize)]
    struct OldEntry {
        end: Option<i64>,
        cause: Option<OldCause>,
    }
    #[derive(serde::Deserialize)]
    struct OldCache {
        version: u32,
        entries: std::collections::BTreeMap<String, OldEntry>,
    }

    for (diagnostic, cause) in [
        ("Not logged in", Cause::ExitedNotSignedIn),
        ("Login has expired", Cause::ExitedExpired),
        ("Permission denied", Cause::ExitedPermission),
        ("fetch failed", Cause::ExitedConnection),
    ] {
        let (f, s) = (fixture(), StandIn::new());
        s.fail("alpha");
        s.diagnostic("alpha", diagnostic);
        s.answer("beta", END);
        s.raw("gamma", "{}");
        let logins = [
            (n("alpha"), Place::Parked),
            (n("beta"), Place::Parked),
            (n("gamma"), Place::Parked),
        ];
        let read = || read_all(&f.store, &f.home, &s.claude(), &logins, 2, false);
        let (first, unsaved) = read();
        assert_eq!(unsaved, None);
        assert_eq!(first[0].cause, Some(cause));
        let path = cache_path(f.store.root());
        let old: OldCache = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(old.version, 1);
        assert_eq!(old.entries.len(), 3);
        assert_eq!(old.entries["alpha"].cause, Some(OldCause::Exited));
        assert_eq!(old.entries["alpha"].end, None);
        assert_eq!(old.entries["beta"].end, Some(epoch(END)));
        assert_eq!(old.entries["gamma"].cause, Some(OldCause::Unparsed));
        assert_eq!(read(), (first.clone(), None), "new readers keep the detail");
        for who in ["alpha", "beta", "gamma"] {
            assert_eq!(s.count(who), 1, "cached {who} must not run again");
        }

        // An older writer drops unknown fields. The generic failure still
        // remains cached, and unrelated times and failures survive.
        let mut cache: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        cache["entries"]["alpha"]
            .as_object_mut()
            .unwrap()
            .remove("exit_detail");
        private(&path, &cache.to_string());
        let (again, unsaved) = read();
        assert_eq!(unsaved, None);
        assert_eq!(again[0].cause, Some(Cause::Exited));
        assert_eq!(again[1..], first[1..]);
        assert_eq!(s.count("alpha"), 1);
    }
}

#[test]
fn issue_3808_auth_status_ignores_unknown_and_late_diagnostics() {
    for diagnostic in [
        format!("\u{1b}[31m{SENTINEL}"),
        format!("{}Not logged in", "é".repeat(4095)),
    ] {
        let (f, s) = (fixture(), StandIn::new());
        s.fail("alpha");
        s.diagnostic("alpha", &diagnostic);
        let mut r = Reader::new(&f.store, &f.home, s.claude(), timeout());
        let end = r.end(&n("alpha"), Place::Parked);
        assert_eq!(end.cause, Some(Cause::Exited));
        assert_eq!(end.text(), "unknown (claude auth status exited non-zero)");
    }
}

#[test]
fn no_login_file_is_unknown_and_runs_nothing() {
    let (f, s) = (fixture(), StandIn::new());
    s.answer("alpha", END);
    fs::remove_file(f.store.root().join("alpha/.credentials.json")).unwrap();
    assert_eq!(end_of(&f, &s, "alpha", Place::Parked), None);
    assert_eq!(s.count("alpha"), 0);
}

#[test]
fn the_cache_only_reader_never_starts_claude() {
    let (f, s) = (fixture(), StandIn::new());
    s.answer("alpha", END);
    let mut r = Reader::new(&f.store, &f.home, Claude::CacheOnly, timeout());
    assert_eq!(r.end(&n("alpha"), Place::Parked), SignInEnd::default());
    assert_eq!(s.count("alpha"), 0);
}

#[test]
fn a_damaged_cache_is_read_as_empty() {
    let (f, s) = (fixture(), StandIn::new());
    s.answer("alpha", END);
    assert_eq!(end_of(&f, &s, "alpha", Place::Parked), Some(epoch(END)));
    private(&cache_path(f.store.root()), "{ damaged");
    assert_eq!(end_of(&f, &s, "alpha", Place::Parked), Some(epoch(END)));
    assert_eq!(s.count("alpha"), 2, "one more run rebuilds it");
}

/// The rows `profile usage` shows for the fixture: `alpha` parked with an
/// end time, `beta` whose `claude` fails, `gamma` live in `~/.claude`, an
/// excluded `delta` and an API-key `key`, which are never read.
fn usage_rows(f: &Fixture, s: &StandIn) -> Vec<super::usage_cmd::Row> {
    s.answer("alpha", END);
    s.fail("beta");
    s.answer("live", "2026-12-11T18:30:00Z");
    let ok = || UsageReport::empty(UsageState::Ok);
    let mut gamma = row("gamma", ok());
    gamma.live_in = true;
    let mut delta = row("delta", ok());
    delta.error = Some(ErrorReason::Excluded);
    let mut key = row("key", ok());
    key.api_key = true;
    let mut rows = vec![row("alpha", ok()), row("beta", ok()), gamma, delta, key];
    // A rotator cycle reads the end times with `claude` and keeps them.
    let mut cycle = Reader::new(&f.store, &f.home, s.claude(), timeout());
    for (name, place) in [("alpha", Place::Parked), ("beta", Place::Parked)] {
        cycle.end(&n(name), place);
    }
    cycle.end(&n("gamma"), Place::Live);
    cycle.save().unwrap();
    let runs = s.count("alpha") + s.count("beta") + s.count("live");
    // `profile usage` without `--sign-in-ends` reads only what was kept
    // and starts no `claude`.
    read_sign_in_ends(&f.store, Some(&f.home), &mut rows, 4, &Claude::CacheOnly);
    let after = s.count("alpha") + s.count("beta") + s.count("live");
    assert_eq!(after, runs, "profile usage starts no claude");
    rows
}

#[test]
fn profile_usage_shows_each_end_time_in_utc_or_unknown() {
    let (f, s) = (fixture(), StandIn::new());
    let rows = usage_rows(&f, &s);
    let json: serde_json::Value = serde_json::from_str(&render_json(&rows)).unwrap();
    let shown: Vec<(&str, &str)> = json
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["profile"].as_str().unwrap(),
                r["sign_in_ends"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        shown,
        [
            ("alpha", END),
            ("beta", "unknown"),
            ("gamma", "2026-12-11T18:30:00Z"),
            ("delta", "unknown"),
            ("key", "unknown"),
        ]
    );
    let text = sign_in_end_block(&rows);
    let lines: Vec<Vec<&str>> = text
        .lines()
        .map(|l| l.split_whitespace().collect())
        .collect();
    assert!(lines.contains(&vec!["alpha", END]), "{text}");
    assert!(
        text.lines().any(|l| l.trim_start().starts_with("beta")
            && l.trim_end()
                .ends_with("unknown (claude auth status exited non-zero)")),
        "the cause shows beside unknown: {text}"
    );
    let beta = &json.as_array().unwrap()[1];
    assert_eq!(
        beta["sign_in_end_cause"],
        "claude auth status exited non-zero"
    );
    assert!(
        json.as_array().unwrap()[0]
            .get("sign_in_end_cause")
            .is_none()
    );
    assert!(
        lines.contains(&vec!["gamma", "2026-12-11T18:30:00Z", "(sign-in", "ended)"]),
        "{text}"
    );
    assert!(lines.contains(&vec!["delta", "unknown"]), "{text}");
    assert_eq!((s.count("delta"), s.count("key")), (0, 0), "never read");
    assert_eq!(s.count("gamma"), 0, "the live row is read in ~/.claude");
    assert_eq!(s.count("live"), 1);
}

#[test]
fn no_token_reaches_the_output_or_the_cache() {
    let (f, s) = (fixture(), StandIn::new());
    let rows = usage_rows(&f, &s);
    let cache = fs::read_to_string(cache_path(f.store.root())).unwrap();
    assert!(cache.contains("alpha"), "the cache was written");
    for text in [render_json(&rows), sign_in_end_block(&rows), cache] {
        assert!(!text.contains(SENTINEL), "a token was shown or kept");
    }
    let mode = fs::metadata(cache_path(f.store.root()))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o077, 0, "the cache is private");
}

/// The fixture's rows for `profile usage`: `alpha` and `beta` parked,
/// `gamma` live in `~/.claude`.
fn plain_rows() -> Vec<super::usage_cmd::Row> {
    let ok = || UsageReport::empty(UsageState::Ok);
    let mut gamma = row("gamma", ok());
    gamma.live_in = true;
    vec![row("alpha", ok()), row("beta", ok()), gamma]
}

#[test]
fn profile_usage_without_the_flag_shows_unknown_for_a_login_no_cycle_read() {
    let (f, s) = (fixture(), StandIn::new());
    s.answer("alpha", END);
    s.answer("live", END);
    let mut rows = plain_rows();
    read_sign_in_ends(&f.store, Some(&f.home), &mut rows, 4, &Claude::CacheOnly);
    assert!(rows.iter().all(|r| r.sign_in_ends.is_none()));
    assert_eq!(s.count("alpha") + s.count("beta") + s.count("live"), 0);
    assert!(!cache_path(f.store.root()).exists(), "nothing is written");
}

#[test]
fn profile_usage_with_the_flag_reads_each_miss_once_and_keeps_it() {
    let (f, s) = (fixture(), StandIn::new());
    s.answer("alpha", END);
    s.fail("beta");
    s.answer("live", "2026-12-11T18:30:00Z");
    let mut rows = plain_rows();
    read_sign_in_ends(&f.store, Some(&f.home), &mut rows, 2, &s.claude());
    let ends: Vec<Option<i64>> = rows.iter().map(|r| r.sign_in_ends).collect();
    assert_eq!(
        ends,
        [Some(epoch(END)), None, Some(epoch("2026-12-11T18:30:00Z"))]
    );
    assert_eq!(
        (s.count("alpha"), s.count("beta"), s.count("live")),
        (1, 1, 1)
    );
    assert_eq!(s.count("gamma"), 0, "the live row is read in ~/.claude");
    // A second run, and the views that read only the cache, find each
    // answer kept. The flag reads a kept failure once more: the retry a
    // person asks for, which no cycle makes.
    let mut again = plain_rows();
    read_sign_in_ends(&f.store, Some(&f.home), &mut again, 2, &s.claude());
    assert_eq!(
        (s.count("alpha"), s.count("beta"), s.count("live")),
        (1, 2, 1),
        "only the failed run is tried again"
    );
    let mut cached = plain_rows();
    read_sign_in_ends(&f.store, Some(&f.home), &mut cached, 2, &Claude::CacheOnly);
    let kept: Vec<Option<i64>> = cached.iter().map(|r| r.sign_in_ends).collect();
    assert_eq!(kept, ends);
    // A token refresh rewrites the live login file: the flag reads it again.
    private(
        &f.home.join(".claude/.credentials.json"),
        &format!("{} ", login_body()),
    );
    let mut refreshed = plain_rows();
    read_sign_in_ends(&f.store, Some(&f.home), &mut refreshed, 2, &s.claude());
    assert_eq!(s.count("live"), 2);
    assert_eq!(refreshed[2].sign_in_ends, ends[2]);
}

#[test]
fn a_cache_that_cannot_be_written_is_reported_on_each_read() {
    let (f, s) = (fixture(), StandIn::new());
    s.answer("alpha", END);
    // A folder where the cache file goes: every write of it fails.
    let path = cache_path(f.store.root());
    fs::create_dir_all(&path).unwrap();
    let logins = [(n("alpha"), Place::Parked)];
    let line = format!("sign-in end cache not written: {}: ", path.display());
    for _ in 0..2 {
        let (ends, unsaved) = read_all(&f.store, &f.home, &s.claude(), &logins, 2, false);
        assert_eq!(ends[0].end, Some(epoch(END)));
        let unsaved = unsaved.expect("the failed write is reported");
        assert!(unsaved.starts_with(&line), "{unsaved}");
    }
    // Nothing was kept, so the second read ran claude again.
    assert_eq!(s.count("alpha"), 2);
}

#[test]
fn a_store_that_cannot_be_listed_keeps_every_cache_entry() {
    let (f, s) = (fixture(), StandIn::new());
    s.answer("alpha", END);
    s.answer("beta", END);
    let both = [(n("alpha"), Place::Parked), (n("beta"), Place::Parked)];
    let (_, unsaved) = read_all(&f.store, &f.home, &s.claude(), &both, 2, false);
    assert_eq!(unsaved, None);
    // The root can be passed through but not listed; alpha signs in again.
    let root = f.store.root().to_path_buf();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o300)).unwrap();
    assert!(f.store.list().is_err(), "the store cannot be listed");
    private(
        &root.join("alpha/.credentials.json"),
        &format!("{} ", login_body()),
    );
    let alpha = [(n("alpha"), Place::Parked)];
    let (_, unsaved) = read_all(&f.store, &f.home, &s.claude(), &alpha, 2, false);
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(unsaved, None);
    assert_eq!(s.count("alpha"), 2, "read again for the changed file");
    // beta's kept result survives, and is not read again.
    let (ends, _) = read_all(&f.store, &f.home, &s.claude(), &both, 2, false);
    assert!(ends.iter().all(|e| e.end == Some(epoch(END))));
    assert_eq!((s.count("alpha"), s.count("beta")), (2, 1));
}

/// Issue #3854: a `claude` started for a login whose refresh token is past
/// its recorded time limit tries a refresh of its own and can empty the
/// login file. No `auth status` runs for such a login, parked or live, and
/// nothing is kept for it; a time limit still ahead runs it as before.
#[test]
fn no_auth_status_runs_for_a_login_whose_refresh_token_has_ended() {
    let (f, s) = (fixture(), StandIn::new());
    s.answer("alpha", END);
    s.answer("live", END);
    let login_until = |expires: i64, ends: i64| {
        serde_json::json!({"claudeAiOauth": {
            "accessToken": SENTINEL,
            "refreshToken": SENTINEL,
            "expiresAt": expires,
            "refreshTokenExpiresAt": ends
        }})
        .to_string()
    };
    let login = |ends: i64| login_until(1, ends);
    let now_ms = chrono::Utc::now().timestamp_millis();
    let parked = f.store.root().join("alpha/.credentials.json");
    let live = f.home.join(".claude/.credentials.json");
    private(&parked, &login(now_ms - 86_400_000));
    private(&live, &login(now_ms - 86_400_000));
    let before = (fs::read(&parked).unwrap(), fs::read(&live).unwrap());

    let mut r = Reader::new(&f.store, &f.home, s.claude(), timeout());
    for (name, place) in [("alpha", Place::Parked), ("gamma", Place::Live)] {
        let known = r.end(&n(name), place);
        assert!(known.end.is_none() && known.cause.is_none(), "{name}");
    }
    r.save().unwrap();
    assert_eq!((s.count("alpha"), s.count("live")), (0, 0), "nothing ran");
    assert_eq!(
        (fs::read(&parked).unwrap(), fs::read(&live).unwrap()),
        before
    );
    assert!(!cache_path(f.store.root()).exists(), "nothing was kept");

    private(&parked, &login(now_ms + 86_400_000));
    assert_eq!(end_of(&f, &s, "alpha", Place::Parked), Some(epoch(END)));
    assert_eq!(s.count("alpha"), 1, "a later time limit runs it");

    // An access token with an hour to run is read without a refresh, so an
    // ended refresh token does not stop `auth status` for it.
    private(&live, &login_until(now_ms + 3_600_000, now_ms - 86_400_000));
    assert_eq!(end_of(&f, &s, "gamma", Place::Live), Some(epoch(END)));
    assert_eq!(s.count("live"), 1, "a usable access token runs it");

    // Inside `REFRESH_MARGIN_SECS` of expiry `claude` would refresh the
    // access token with the ended refresh token: nothing runs for it.
    s.answer("beta", END);
    let margin_ms = super::usage_direct::REFRESH_MARGIN_SECS * 1000;
    let beta = f.store.root().join("beta/.credentials.json");
    private(
        &beta,
        &login_until(now_ms + margin_ms / 2, now_ms - 86_400_000),
    );
    let before = fs::read(&beta).unwrap();
    assert_eq!(end_of(&f, &s, "beta", Place::Parked), None);
    assert_eq!(s.count("beta"), 0, "nothing ran inside the margin");
    assert_eq!(fs::read(&beta).unwrap(), before);
}
