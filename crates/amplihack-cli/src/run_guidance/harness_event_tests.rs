use super::*;
use std::os::unix::fs::PermissionsExt;
use std::sync::mpsc;
use std::time::Duration;

fn private_root() -> tempfile::TempDir {
    let root = tempfile::tempdir().expect("tempdir");
    std::fs::set_permissions(root.path(), std::fs::Permissions::from_mode(0o700)).expect("chmod");
    root
}

/// Arms a wait here, then waits on a thread; the channel reports its end.
fn armed_waiter(root: &Path, harness: &str) -> mpsc::Receiver<Result<(), GuideError>> {
    let armed = arm_answer_wait(root, harness).expect("the wait arms");
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(armed.wait());
    });
    rx
}

#[test]
fn a_tool_call_on_the_same_harness_ends_the_wait() {
    let root = private_root();
    let rx = armed_waiter(root.path(), "codex");
    assert_eq!(record_answer(root.path(), "codex"), None);
    let ended = rx
        .recv_timeout(Duration::from_secs(30))
        .expect("the wait ended");
    assert_eq!(ended, Ok(()));
}

#[test]
fn a_tool_call_on_another_harness_leaves_the_wait() {
    let root = private_root();
    let rx = armed_waiter(root.path(), "codex");
    assert_eq!(record_answer(root.path(), "claude"), None);
    assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
    assert_eq!(record_answer(root.path(), "codex"), None);
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(30))
            .expect("the wait ended"),
        Ok(())
    );
}

#[test]
fn recording_with_no_waiter_creates_nothing() {
    let root = private_root();
    assert_eq!(record_answer(root.path(), "copilot"), None);
    assert!(!root.path().join("events").exists());
}

#[test]
fn an_unknown_harness_is_a_usage_error() {
    let root = private_root();
    assert!(matches!(
        arm_answer_wait(root.path(), "other"),
        Err(GuideError::Usage(_))
    ));
    assert_eq!(record_answer(root.path(), "other"), None);
}

#[test]
fn a_missing_work_root_is_not_found() {
    let root = private_root();
    let missing = root.path().join("absent");
    assert!(matches!(
        arm_answer_wait(&missing, "codex"),
        Err(GuideError::NotFound(_))
    ));
    assert!(!missing.exists());
}
