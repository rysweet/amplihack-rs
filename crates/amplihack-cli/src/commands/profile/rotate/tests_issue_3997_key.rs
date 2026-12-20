//! Issue #3997, case C: a move onto the API-key profile needs an accepted
//! call on it in the same cycle, as a move onto a credit login does. An
//! exhausted key then stays out on every cycle that would move onto it,
//! and nothing is stored between cycles.
//!
//! The real `run_cycle` runs on the #1804 cycle fixture: `work` live and at
//! 100% of its session, `api-key` marked as the API-key profile, a private
//! HOME and profile root, the login check passing (`Ctx.key_check`), and
//! the accepted-call check a stub (`Ctx.call_check`) that counts its calls.
//! No `claude` starts and no request is made. The tests assert on the
//! outcome, the live login, the stub's calls and the saved ledger, and pin
//! no wording. The stub also asserts that the key's call is made on the
//! home key (`key == true`): the key is never in the profile's own files
//! (`key_check`), so a call made there could never be accepted.
//!
//! The last tests run the production check (`call_check::check`) against
//! a stand-in `claude` on `PATH`, under a private HOME whose live plan
//! login has a refresh token past its time limit and whose `~/.claude.json`
//! sets a key. The key's call does not read that login, so the refresh
//! guard of issue #3854 must not keep the key out (`usage_cmd::CallVia`).

use super::cycle::{Ctx, CycleOutcome, Mode, run_cycle};
use super::tests_issue_1804_cycle::{KEY, fx};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::usage_cmd::CallAnswer;
use std::sync::Mutex;

/// What the stub answers, and the logins it was called on.
static ANSWER: Mutex<CallAnswer> = Mutex::new(CallAnswer::Declined);
static CALLED: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// The stub's state is shared, so these tests run one at a time.
static SERIAL: Mutex<()> = Mutex::new(());

fn stub(_: &Ctx, who: &ProfileName, key: bool, _: std::time::Duration) -> CallAnswer {
    assert_eq!(
        key,
        who.as_str() == KEY,
        "the call on {who} is made on the home key only for the API-key profile"
    );
    CALLED.lock().unwrap().push(who.as_str().to_string());
    *ANSWER.lock().unwrap()
}

fn called() -> Vec<String> {
    std::mem::take(&mut *CALLED.lock().unwrap())
}

/// The keys older binaries stored their marks under.
const OLD_KEYS: [&str; 2] = ["overflow_blocked", "platform_block"];

#[cfg(target_os = "linux")]
#[test]
fn an_exhausted_key_stays_out_on_every_cycle_that_would_move_onto_it() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let f = fx();
    *ANSWER.lock().unwrap() = CallAnswer::Declined;
    called();
    let mut c = f.ctx(|_| Ok("fake"));
    c.call_check = Some(stub);
    for cycle in 1..=2 {
        let got = run_cycle(&mut c, Mode::Watch).unwrap();
        assert_ne!(
            got,
            CycleOutcome::Swapped,
            "cycle {cycle}: {:?}",
            f.logged()
        );
        assert_eq!(
            f.home_login(),
            Some(f.live),
            "cycle {cycle}: work stays live"
        );
        assert_eq!(
            called(),
            vec![KEY.to_string()],
            "cycle {cycle}: one call on the key"
        );
        let l = f.rs.load_ledger().unwrap().unwrap();
        assert_eq!(l.live.as_deref(), Some("work"), "cycle {cycle}");
    }
    let raw = std::fs::read_to_string(&f.rs.ledger).unwrap();
    for key in OLD_KEYS {
        assert!(!raw.contains(key), "the ledger stores no mark: {raw}");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_key_whose_call_is_accepted_is_moved_onto_after_one_call() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let f = fx();
    *ANSWER.lock().unwrap() = CallAnswer::Accepted;
    called();
    let mut c = f.ctx(|_| Ok("fake"));
    c.call_check = Some(stub);
    let got = run_cycle(&mut c, Mode::Watch).unwrap();
    assert_eq!(got, CycleOutcome::Swapped, "{:?}", f.logged());
    assert_eq!(f.home_login(), Some(f.key), "the key's login is live");
    assert_eq!(called(), vec![KEY.to_string()], "one call on the key");
}

/// Issue #3997, case C: the cycle that reads a step's key event passes the
/// key over on that event alone. It makes no call on the key, so a call
/// that would be accepted cannot bring it back in that cycle; the next
/// cycle, with no event, makes its one call and moves onto the key.
#[cfg(target_os = "linux")]
#[test]
fn the_cycle_that_reads_a_key_event_passes_the_key_over_with_no_call() {
    use super::spend_blocks::KEY_EXHAUSTED;
    use super::step_block::{handoff, note_key_limit};
    use crate::commands::profile::auto_switch::kit::now;
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let f = fx();
    *ANSWER.lock().unwrap() = CallAnswer::Accepted;
    called();
    let key = ProfileName::parse(KEY).unwrap();
    note_key_limit(&f.root, Some(&key), now() - 60, None, KEY_EXHAUSTED);
    assert_eq!(handoff::pending(&f.rs).len(), 1, "one hand-off on the key");
    let mut c = f.ctx(|_| Ok("fake"));
    c.call_check = Some(stub);

    let got = run_cycle(&mut c, Mode::Watch).unwrap();
    assert_ne!(got, CycleOutcome::Swapped, "{:?}", f.logged());
    assert_eq!(f.home_login(), Some(f.live), "work stays live");
    assert!(
        called().is_empty(),
        "the event cycle makes no call on the key"
    );
    assert!(
        handoff::pending(&f.rs).is_empty(),
        "the hand-off is read once"
    );

    let got = run_cycle(&mut c, Mode::Watch).unwrap();
    assert_eq!(got, CycleOutcome::Swapped, "{:?}", f.logged());
    assert_eq!(f.home_login(), Some(f.key), "the key's login is live");
    assert_eq!(called(), vec![KEY.to_string()], "one call on the key");
    let raw = std::fs::read_to_string(&f.rs.ledger).unwrap();
    for k in OLD_KEYS {
        assert!(!raw.contains(k), "the ledger stores no mark: {raw}");
    }
}

// --- The production check, with the live plan login's refresh token ended ---

use super::super::spend_blocks::call_check;
use super::tests_issue_3768_check::private_env;
use crate::commands::profile::usage_cmd::{self, CallFault, CallVia};
use crate::test_support::{EnvGuard, env_lock, sh_quote, write_executable};
use std::path::{Path, PathBuf};

/// A stand-in `claude` in `dir/bin` that answers `--version`, writes each
/// other call's arguments to `dir/calls`, and answers `ok`.
fn stand_in(dir: &Path) -> PathBuf {
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let body = format!(
        "#!/bin/sh\n\
         [ \"$1\" = --version ] && {{ echo 2.1.247; exit 0; }}\n\
         echo \"$*\" >> {calls}\n\
         echo ok\n",
        calls = sh_quote(&dir.join("calls").to_string_lossy()),
    );
    write_executable(&bin.join("claude"), &body);
    bin
}

fn stand_in_calls(dir: &Path) -> usize {
    std::fs::read_to_string(dir.join("calls"))
        .unwrap_or_default()
        .lines()
        .count()
}

fn on_path(bin: &Path) -> EnvGuard {
    let path = std::env::var("PATH").unwrap_or_default();
    let path = format!("{}:{path}", bin.display());
    let mut g = EnvGuard::set([("PATH", path.as_str())]);
    for var in ["AMPLIHACK_CLAUDE_BINARY_PATH", "CLAUDE_BINARY_PATH"] {
        g.clear(var);
    }
    g
}

/// Rewrites the live login in `home/.claude` with an access token past its
/// expiry and a refresh token past its time limit, keeping its fixture
/// identity.
fn end_live_refresh(home: &Path) {
    let path = home
        .join(".claude")
        .join(super::tests_issue_1804_cycle::CREDS);
    let mut doc: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let now_ms = chrono::Utc::now().timestamp_millis();
    doc["claudeAiOauth"] = serde_json::json!({
        "accessToken": "FAKE-ACCESS-3997-a",
        "refreshToken": "FAKE-REFRESH-3997-a",
        "expiresAt": now_ms - 60_000,
        "refreshTokenExpiresAt": now_ms - 86_400_000,
        "scopes": ["user:inference", "user:profile"],
        "subscriptionType": "max"
    });
    std::fs::write(&path, doc.to_string()).unwrap();
}

/// `work`'s `~/.claude.json` with a key in it.
const HOME_WITH_KEY: &str = r#"{"oauthAccount":{"accountUuid":"u-work",
    "emailAddress":"work@example.com"},"primaryApiKey":"SENTINEL-3997-KEY"}"#;

#[cfg(target_os = "linux")]
#[test]
fn a_key_is_moved_onto_when_the_live_plan_logins_refresh_token_has_ended() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let bin = stand_in(dir.path());
    let f = fx();
    let mut c = f.ctx(|_| Ok("fake"));
    c.call_check = Some(call_check::check);
    let _env = private_env(&f, &c);
    let _path = on_path(&bin);
    end_live_refresh(&c.home);
    super::tests_swap::private(&c.home.join(".claude.json"), HOME_WITH_KEY);
    let key = ProfileName::parse(KEY).unwrap();
    let t = std::time::Duration::from_secs(20);
    // The call on the plan login live in `~/.claude` is not started: its
    // refresh token has ended.
    assert_eq!(
        usage_cmd::call_accepted(&f.store, &key, CallVia::Live, None, t),
        CallAnswer::Unanswered(CallFault::RefreshEnded)
    );
    assert_eq!(stand_in_calls(dir.path()), 0);
    let got = run_cycle(&mut c, Mode::Watch).unwrap();
    assert_eq!(got, CycleOutcome::Swapped, "{:?}", f.logged());
    assert_eq!(f.home_login(), Some(f.key), "the key's login is live");
    assert_eq!(stand_in_calls(dir.path()), 1, "one call on the key");
}

#[cfg(target_os = "linux")]
#[test]
fn a_call_on_the_home_key_with_no_key_set_starts_no_claude() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let bin = stand_in(dir.path());
    let f = fx();
    let c = f.ctx(|_| Ok("fake"));
    let _env = private_env(&f, &c);
    let _path = on_path(&bin);
    let key = ProfileName::parse(KEY).unwrap();
    let t = std::time::Duration::from_secs(20);
    assert_eq!(
        usage_cmd::call_accepted(&f.store, &key, CallVia::HomeKey, None, t),
        CallAnswer::Unanswered(CallFault::NoHomeKey)
    );
    assert_eq!(stand_in_calls(dir.path()), 0, "no claude started");
}
