//! Issue #3491: a Cargo target folder inside a run's own folder, such as the
//! build goal's `build-goal/build.X/cargo-target`, does not outlive the run,
//! and `amplihack cleanup` lists one that was left behind.
//!
//! Drives the real `amplihack recipe run` with the stub runner of
//! `issue_2738_support`, inside that fixture's tempfile root and temporary
//! home. The stub makes the build goal state folder inside the run folder the
//! runner is given. Nothing touches a real home, work root or live run.
//!
//! Contract:
//! - at run end the tagged `cargo-target` is gone and a line on stderr names
//!   it; the identity file, the turn log and an untagged folder stay as they
//!   were; the run still succeeds;
//! - a tagged folder left in an ended run's folder is listed by a dry run of
//!   `amplihack cleanup` as `run-target` and stays on disk.

#![cfg(unix)]

use crate::issue_2738_support::{Fixture, succeeds};
use std::fs;
use std::path::PathBuf;

fn run_with_build_goal(f: &Fixture, label: &str) -> (std::process::Output, PathBuf) {
    let out = Fixture::finish(
        label,
        f.command(label)
            .env("ISSUE_3491_BUILD_GOAL", "1")
            .env_remove("AMPLIHACK_RUN_ID"),
    );
    succeeds(&out);
    let run_dir = PathBuf::from(f.observed_str(label, "run_dir"));
    (out, run_dir.join("build-goal/build.Fx3491"))
}

#[test]
fn a_build_goal_cargo_target_is_removed_at_run_end_and_the_state_folder_stays() {
    let f = Fixture::new();
    let (out, state) = run_with_build_goal(&f, "state");

    let target = state.join("cargo-target");
    assert!(!target.exists(), "the tagged cargo-target was left");
    assert_eq!(
        fs::read_to_string(state.join("identity.json")).unwrap(),
        "identity\n"
    );
    assert_eq!(
        fs::read_to_string(state.join("turns/001/push.log")).unwrap(),
        "push log\n"
    );
    assert_eq!(
        fs::read_to_string(state.join("plain-target/debug/blob")).unwrap(),
        "not build output\n",
        "a folder without CACHEDIR.TAG is not removed"
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    let target_text = target.to_str().unwrap();
    assert!(
        stderr
            .lines()
            .any(|l| l.starts_with("amplihack: ") && l.contains(target_text)),
        "no line names {target:?}:\n{stderr}"
    );
}

#[test]
fn a_build_goal_cargo_target_left_in_an_ended_run_is_listed_by_a_dry_run() {
    let f = Fixture::new();
    let (_, state) = run_with_build_goal(&f, "left");

    // Put back a tagged target, as one left by a run that ended before the
    // end-of-run removal existed.
    let target = state.join("cargo-target");
    fs::create_dir_all(target.join("debug")).unwrap();
    fs::write(
        target.join("CACHEDIR.TAG"),
        "Signature: 8a477f597d28d172789f06886806bc55\n",
    )
    .unwrap();
    fs::write(target.join("debug/blob"), vec![7u8; 4096]).unwrap();

    let out = Fixture::finish(
        "cleanup dry run",
        f.amplihack(&["cleanup", "--format", "json", "--only", "run-target"])
            .env("AMPLIHACK_CLEANUP_KEEP_HOURS", "0"),
    );
    assert!(
        out.status.success(),
        "cleanup failed: {}\n{}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["dry_run"], true);
    let target_text = target.to_str().unwrap();
    let listed: Vec<&serde_json::Value> = report["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["path"] == target_text)
        .collect();
    assert_eq!(listed.len(), 1, "{report:#}");
    assert_eq!(listed[0]["category"], "run-target", "{report:#}");
    assert_eq!(listed[0]["action"], "would-remove", "{report:#}");
    assert!(
        report["entries"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| !e["path"].as_str().unwrap_or("").contains("plain-target")),
        "{report:#}"
    );
    assert!(
        target.join("debug/blob").exists(),
        "a dry run removes nothing"
    );
    assert!(state.join("identity.json").exists());
}
