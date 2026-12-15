use super::*;
use amplihack_utils::codex_capacity::{Window, WindowName};
use std::sync::mpsc;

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

/// Arms a wait here, then waits on a thread; the channel reports its end.
fn armed(dir: &Path, reset: Option<i64>) -> mpsc::Receiver<Result<LimitEnd, GuideError>> {
    let wait = arm_limit_wait(dir, "auth.json", reset, me()).expect("the wait arms");
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(wait.wait());
    });
    rx
}

#[test]
fn a_changed_login_ends_the_wait() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(dir.path().join("auth.json"), b"first").expect("write");
    let rx = armed(dir.path(), None);
    std::fs::write(dir.path().join("auth.json"), b"second").expect("write");
    let ended = rx.recv_timeout(Duration::from_secs(30)).expect("ended");
    assert_eq!(ended, Ok(LimitEnd::LoginChanged));
}

#[test]
fn a_write_of_the_same_login_or_another_file_leaves_the_wait() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(dir.path().join("auth.json"), b"same").expect("write");
    let rx = armed(dir.path(), None);
    std::fs::write(dir.path().join("auth.json"), b"same").expect("write");
    std::fs::write(dir.path().join("history.jsonl"), b"x").expect("write");
    assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
    std::fs::write(dir.path().join("auth.json"), b"other").expect("write");
    let ended = rx.recv_timeout(Duration::from_secs(30)).expect("ended");
    assert_eq!(ended, Ok(LimitEnd::LoginChanged));
}

#[test]
fn a_login_made_in_a_folder_that_did_not_exist_ends_the_wait() {
    let root = tempfile::tempdir().expect("tempdir");
    let dir = root.path().join(".codex");
    let wait = arm_limit_wait(&dir, "auth.json", None, me()).expect("the wait arms");
    std::fs::create_dir(&dir).expect("mkdir");
    std::fs::write(dir.join("auth.json"), b"login").expect("write");
    // Both events are queued before the wait starts, so its end depends on
    // them alone.
    assert_eq!(wait.wait(), Ok(LimitEnd::LoginChanged));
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
    let wait = arm_with(&dir, "auth.json", None, me(), &mut make).expect("the wait arms");
    let real = std::fs::canonicalize(&dir).expect("canonical");
    assert_eq!(wait.watched(), real.as_path());
    std::fs::write(dir.join("auth.json"), b"login").expect("write");
    assert_eq!(wait.wait(), Ok(LimitEnd::LoginChanged));
}

#[test]
fn a_stated_reset_ends_the_wait() {
    let dir = tempfile::tempdir().expect("tempdir");
    let rx = armed(dir.path(), Some(now() + 1));
    let ended = rx.recv_timeout(Duration::from_secs(30)).expect("ended");
    assert_eq!(ended, Ok(LimitEnd::Reset));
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
    assert_eq!(login_file("other", env(None)), None);
    assert_eq!(login_file("codex", |_: &str| None), None);
}
