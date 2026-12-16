//! A resume that arrives while the pausing attempt is still exiting. That
//! attempt has written `ended_at` and `paused` to `run.json` and still holds
//! `recovery/owner.lock`, as every live `recipe run` does until its process
//! exits. The test holds that lock itself in place of the exiting attempt.
//! Nothing sleeps, polls or reads a clock.

#![cfg(target_os = "linux")]

use std::fs;
use std::os::fd::AsRawFd;

use serde_json::{Value, json};

use super::fixture::Paused;
use crate::support::recipe_guide::{private_file, show};

fn run_json(dir: &std::path::Path) -> Value {
    serde_json::from_str(&fs::read_to_string(dir.join("run.json")).unwrap()).unwrap()
}

#[test]
fn a_resume_while_the_pausing_attempt_holds_its_lock_changes_nothing() {
    let p = Paused::new("answer", "{}");
    let path = p.f.root.join("answer.txt");
    let p = Paused {
        params: json!({"path": path}).to_string(),
        ..p
    };
    let dir = p.run_to_pause(&[]);
    let run_id = dir.file_name().unwrap().to_str().unwrap().to_string();
    // The answer is there, so only a live attempt can stop the resume.
    private_file(&path, "go on");
    let before = fs::read_to_string(dir.join("run.json")).unwrap();
    assert_eq!(run_json(&dir)["outcome"], "paused");

    let owner = fs::OpenOptions::new()
        .read(true)
        .open(dir.join("recovery").join("owner.lock"))
        .expect("a run that paused leaves its owner lock file");
    // SAFETY: flock on the descriptor `owner` owns; released when it drops.
    let rc = unsafe { libc::flock(owner.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    assert_eq!(rc, 0, "the paused run's lock is free once it has exited");

    let early = p.resume(&run_id);
    assert!(!early.status.success(), "{}", show(&early));
    assert_eq!(
        fs::read_to_string(dir.join("run.json")).unwrap(),
        before,
        "run.json still says paused: {}",
        show(&early)
    );
    assert_eq!(p.attempts(), 1, "no second attempt: {}", show(&early));
    assert!(p.record_bytes(&dir).is_some(), "the record is kept");

    // Once the pausing attempt has exited, the same resume starts the run.
    drop(owner);
    let result = p.resume_to_end(&dir);
    assert_eq!(result["text"], "go on");
    assert_eq!(p.attempts(), 2);
}
