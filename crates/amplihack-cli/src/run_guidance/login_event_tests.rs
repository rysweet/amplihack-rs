use super::*;
use amplihack_utils::codex_capacity::{AccountResult, Window, WindowName};

fn me() -> u32 {
    std::process::id()
}

fn window(used: f64, resets_at: Option<i64>) -> Window {
    Window {
        name: WindowName::Primary,
        used_percent: Some(used),
        window_minutes: Some(300),
        resets_at,
    }
}

/// Arms a wait on `auth.json` in `dir`.
///
/// Issue #3914: no test here decides its result with a receive timeout.
/// Each queues the events it means before calling `step`, so the wait's
/// end depends on those events alone however loaded the host is, and a
/// broken rule fails an assertion instead of blocking; the one that waits
/// for a reset calls `wait` and waits on the wait's own deadline.
fn armed(dir: &Path, reset: Option<i64>) -> LimitWait {
    arm_limit_wait(dir, "auth.json", reset, me()).expect("the wait arms")
}

#[test]
fn a_changed_login_ends_the_wait() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(dir.path().join("auth.json"), b"first").expect("write");
    let mut wait = armed(dir.path(), None);
    std::fs::write(dir.path().join("auth.json"), b"second").expect("write");
    assert_eq!(wait.step(), Ok(Some(LimitEnd::LoginChanged)));
}

#[test]
fn a_write_of_the_same_login_or_another_file_leaves_the_wait() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(dir.path().join("auth.json"), b"same").expect("write");
    let mut wait = armed(dir.path(), None);
    std::fs::write(dir.path().join("auth.json"), b"same").expect("write");
    std::fs::write(dir.path().join("history.jsonl"), b"x").expect("write");
    // The write of `auth.json` is queued, so this wake returns at once; it
    // finds the same login and the wait goes on.
    assert_eq!(wait.step(), Ok(None));
    std::fs::write(dir.path().join("auth.json"), b"other").expect("write");
    assert_eq!(wait.step(), Ok(Some(LimitEnd::LoginChanged)));
}

#[test]
fn a_login_made_in_a_folder_that_did_not_exist_ends_the_wait() {
    let root = tempfile::tempdir().expect("tempdir");
    let dir = root.path().join(".codex");
    let mut wait = arm_limit_wait(&dir, "auth.json", None, me()).expect("the wait arms");
    std::fs::create_dir(&dir).expect("mkdir");
    std::fs::write(dir.join("auth.json"), b"login").expect("write");
    // Both events are queued before the first wake, so its end depends on
    // them alone. The rule that a wait on a folder above moves to the login
    // folder is tested by
    // `a_wait_on_a_folder_above_moves_to_the_login_folder_when_it_appears`.
    assert_eq!(wait.step(), Ok(Some(LimitEnd::LoginChanged)));
}

#[test]
fn a_wait_on_a_folder_above_moves_to_the_login_folder_when_it_appears() {
    let root = tempfile::tempdir().expect("tempdir");
    let dir = root.path().join(".codex");
    let mut wait = arm_limit_wait(&dir, "auth.json", None, me()).expect("the wait arms");
    std::fs::create_dir(&dir).expect("mkdir");
    assert_eq!(wait.step(), Ok(None));
    let real = std::fs::canonicalize(&dir).expect("canonical");
    assert_eq!(wait.watched(), real.as_path());
    std::fs::write(dir.join("auth.json"), b"login").expect("write");
    assert_eq!(wait.step(), Ok(Some(LimitEnd::LoginChanged)));
}

#[test]
fn a_login_folder_made_while_the_watch_is_set_up_is_watched() {
    let root = tempfile::tempdir().expect("tempdir");
    let dir = root.path().join(".codex");
    let made = dir.clone();
    let mut make = move || std::fs::create_dir_all(&made).expect("mkdir");
    let mut wait = arm_with(&dir, "auth.json", None, me(), &mut make).expect("the wait arms");
    let real = std::fs::canonicalize(&dir).expect("canonical");
    assert_eq!(wait.watched(), real.as_path());
    std::fs::write(dir.join("auth.json"), b"login").expect("write");
    assert_eq!(wait.step(), Ok(Some(LimitEnd::LoginChanged)));
}

#[test]
fn a_stated_reset_that_has_come_ends_the_wait_at_once() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut wait = armed(dir.path(), Some(now()));
    assert_eq!(wait.step(), Ok(Some(LimitEnd::Reset)));
}

#[test]
fn a_stated_reset_ends_the_wait() {
    // The wait blocks until its own deadline, then sees the reset has come.
    // Nothing else is queued, so only the reset can end it.
    let dir = tempfile::tempdir().expect("tempdir");
    let wait = armed(dir.path(), Some(now() + 1));
    assert_eq!(wait.wait(), Ok(LimitEnd::Reset));
}

#[test]
fn the_stated_reset_is_the_earliest_of_a_window_at_its_limit() {
    let mut reading = Reading::default();
    reading.windows = vec![window(40.0, Some(100)), window(100.0, Some(500))];
    assert_eq!(stated_reset(&reading), Some(500));
    reading.windows.push(window(100.0, Some(300)));
    assert_eq!(stated_reset(&reading), Some(300));
    reading.windows = vec![window(100.0, None), window(99.0, Some(10))];
    assert_eq!(stated_reset(&reading), None);
}

/// Issue #2005: the wait of a step under the profiles root ends when any
/// account there has room, the second one here. The instants are long past
/// on the system's clock, so the armed wait ends without blocking.
#[test]
fn the_wait_ends_when_the_first_of_the_accounts_has_room() {
    let row = |label: &str, windows| {
        let mut reading = Reading::default();
        reading.windows = windows;
        AccountResult::new(label, PathBuf::from(label), Outcome::Ok(reading), 1_000)
    };
    let rows = [
        row(
            "first",
            vec![window(100.0, Some(9_000)), window(100.0, Some(2_000))],
        ),
        row("second", vec![window(100.0, Some(3_000))]),
        row("roomy", vec![window(40.0, Some(1_500))]),
        row(
            "unstated",
            vec![window(100.0, None), window(100.0, Some(1_600))],
        ),
        row("passed", vec![window(100.0, Some(900))]),
    ];
    let reset = first_room(&rows, 1_000);
    assert_eq!(reset, Some(3_000));
    let dir = tempfile::tempdir().expect("tempdir");
    assert_eq!(armed(dir.path(), reset).wait(), Ok(LimitEnd::Reset));
}

#[test]
fn each_harness_has_its_login_file_and_its_own_folder_wins() {
    let env = |own: Option<&'static str>| {
        move |k: &str| match k {
            "HOME" => Some("/home/someone".to_string()),
            _ if Some(k) == own => Some("/elsewhere".to_string()),
            _ => None,
        }
    };
    assert_eq!(
        login_file("codex", env(None)),
        Some((PathBuf::from("/home/someone/.codex"), "auth.json"))
    );
    assert_eq!(
        login_file("codex", env(Some("CODEX_HOME"))),
        Some((PathBuf::from("/elsewhere"), "auth.json"))
    );
    assert_eq!(
        login_file("claude", env(Some("CLAUDE_CONFIG_DIR"))),
        Some((PathBuf::from("/elsewhere"), ".credentials.json"))
    );
    assert_eq!(
        login_file("copilot", env(None)),
        Some((PathBuf::from("/home/someone/.copilot"), "config.json"))
    );
    assert_eq!(
        login_file("gemini", env(None)),
        Some((PathBuf::from("/home/someone/.gemini"), "oauth_creds.json"))
    );
    assert_eq!(
        login_file("gemini", env(Some("GEMINI_CLI_HOME"))),
        Some((PathBuf::from("/elsewhere/.gemini"), "oauth_creds.json"))
    );
    assert_eq!(login_file("other", env(None)), None);
    assert_eq!(login_file("codex", |_: &str| None), None);
    // Issue #3827: agy's sign-in is never read, so no wait watches it.
    assert_eq!(login_file("agy", env(None)), None);
}

/// Issue #3819: a drive started from inside a Gemini session inherits that
/// launch's private home, which is removed when the session ends. The wait
/// watches the user's own login.
#[test]
fn a_gemini_wait_inside_a_gemini_session_watches_the_users_login() {
    let var = |user: Option<&'static str>| {
        move |k: &str| match k {
            "GEMINI_CLI_HOME" => Some("/a/runtime/gemini-home-12-abc".to_string()),
            "AMPLIHACK_GEMINI_USER_HOME" => user.map(str::to_string),
            "HOME" => Some("/home/someone".to_string()),
            _ => None,
        }
    };
    assert_eq!(
        login_file("gemini", var(Some("/second"))),
        Some((PathBuf::from("/second/.gemini"), "oauth_creds.json"))
    );
    assert_eq!(
        login_file("gemini", var(None)),
        Some((PathBuf::from("/home/someone/.gemini"), "oauth_creds.json"))
    );
}
