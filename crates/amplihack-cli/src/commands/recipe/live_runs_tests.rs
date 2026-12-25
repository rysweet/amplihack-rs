//! Issue #3161: the pull request fields in a session pointer, and the shared
//! resolver that turns them into one pull request.
//!
//! Contract:
//! - `guide_records::Pointer` gains `pr_url` and `pr_number`, both
//!   `Option<String>`, read from the pointer line as `run_id` is;
//! - `crate::run_guidance::env::pr_ref_from_context(&BTreeMap<String,String>,
//!   &Path) -> Option<PrRef>` is the one resolver. Owner and repo compare
//!   case-insensitively in `PrRef::same_pr`. A number-only context resolves
//!   against the origin of the working folder; with none, it is `None`.
//!
//! Liveness, reachability and the refusal are covered through the real binary
//! in `tests/issue_3161_pr_url_live_run.rs`, where a process record and a
//! start time exist.

use super::guide_records::{LOG_POINTER_PREFIX, scan};
use crate::run_guidance::env::pr_ref_from_context;
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

fn ctx(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
        .collect()
}

fn private_log_dir(root: &Path) -> std::path::PathBuf {
    let dir = root.join("recipe-logs");
    fs::create_dir_all(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    dir
}

fn write_log(dir: &Path, session: &str, pointer: serde_json::Value) {
    let path = dir.join(format!("{session}.log"));
    fs::write(&path, format!("{LOG_POINTER_PREFIX}{pointer}\n")).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
}

#[test]
fn a_pointer_carries_the_pull_request_url_and_number() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = private_log_dir(&tmp.path().canonicalize().unwrap());
    write_log(
        &dir,
        "with-pr",
        serde_json::json!({
            "run_id": "c-1",
            "pr_url": "https://github.com/o/r/pull/7",
            "pr_number": "7",
        }),
    );
    write_log(&dir, "without-pr", serde_json::json!({"run_id": "c-2"}));
    let scanned = scan(&dir);
    let by_run = |id: &str| {
        scanned
            .records
            .iter()
            .find(|p| p.run_id.as_deref() == Some(id))
            .unwrap_or_else(|| panic!("no record for {id}"))
    };
    assert_eq!(
        by_run("c-1").pr_url.as_deref(),
        Some("https://github.com/o/r/pull/7")
    );
    assert_eq!(by_run("c-1").pr_number.as_deref(), Some("7"));
    // A pointer from 1.2.215 has neither, and is still read.
    assert_eq!(by_run("c-2").pr_url, None);
    assert_eq!(by_run("c-2").pr_number, None);
}

#[test]
fn the_resolver_takes_a_valid_url_and_refuses_an_invalid_one() {
    let wd = tempfile::tempdir().unwrap();
    let pr = pr_ref_from_context(
        &ctx(&[("pr_url", "https://github.com/o/r/pull/7")]),
        wd.path(),
    )
    .expect("a valid URL resolves");
    assert_eq!(
        (pr.owner.as_str(), pr.repo.as_str(), pr.number),
        ("o", "r", 7)
    );
    for bad in [
        "https://example.com/o/r/pull/7",
        "https://github.com/o/r/pull/0",
        "https://github.com/o/r/issues/7",
        "not a url",
    ] {
        assert!(
            pr_ref_from_context(&ctx(&[("pr_url", bad)]), wd.path()).is_none(),
            "{bad}"
        );
    }
}

#[test]
fn a_bare_number_with_no_origin_does_not_match_any_pull_request() {
    let wd = tempfile::tempdir().unwrap();
    assert!(pr_ref_from_context(&ctx(&[("pr_number", "7")]), wd.path()).is_none());
}

#[test]
fn a_context_with_no_pull_request_resolves_to_none() {
    let wd = tempfile::tempdir().unwrap();
    assert!(pr_ref_from_context(&ctx(&[("task", "x")]), wd.path()).is_none());
}

/// A number-only pointer resolves its repository with
/// `git remote get-url origin`. Every past run leaves a pointer, so a
/// pointer whose number is not the one asked for is passed over without
/// running git; the one whose number matches still resolves.
#[test]
fn a_number_only_pointer_is_resolved_only_for_its_own_number() {
    use super::guide_records::Pointer;
    use super::live_runs::pointer_pr;
    let repo = tempfile::tempdir().unwrap();
    let git = |args: &[&str]| {
        let status = amplihack_git::command_in(repo.path())
            .args(args)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?}");
    };
    git(&["init", "-q"]);
    git(&[
        "remote",
        "add",
        "origin",
        "https://github.com/Owner/Repo.git",
    ]);
    let record = Pointer {
        pr_number: Some("7".to_string()),
        cwd: Some(repo.path().display().to_string()),
        ..Pointer::default()
    };
    let found = pointer_pr(&record, 7).expect("the matching number resolves");
    assert_eq!(
        (found.owner.as_str(), found.repo.as_str(), found.number),
        ("Owner", "Repo", 7)
    );
    assert!(pointer_pr(&record, 8).is_none());
    // Issue #4081: git is not run in a folder others can write.
    use std::os::unix::fs::PermissionsExt;
    let mode = |m| std::fs::set_permissions(repo.path(), std::fs::Permissions::from_mode(m));
    mode(0o777).unwrap();
    assert!(pointer_pr(&record, 7).is_none());
    mode(0o700).unwrap();
    // A URL is parsed whatever the number asked for; the caller compares.
    let by_url = Pointer {
        pr_url: Some("https://github.com/o/r/pull/9".to_string()),
        pr_number: Some("7".to_string()),
        ..Pointer::default()
    };
    assert_eq!(pointer_pr(&by_url, 8).map(|p| p.number), Some(9));
}

/// A private folder chain `<run>/autodrive-state/turns/<n>` with `goal`
/// written to `goal.json` in turn `n` when given.
fn drive_turn(run: &Path, n: &str, goal: Option<serde_json::Value>) {
    let mut dir = run.to_path_buf();
    for part in ["autodrive-state", "turns", n] {
        dir = dir.join(part);
        fs::create_dir_all(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    }
    if let Some(goal) = goal {
        let path = dir.join("goal.json");
        fs::write(&path, goal.to_string()).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    }
}

fn private_run(tmp: &Path) -> std::path::PathBuf {
    let run = tmp.canonicalize().unwrap().join("run");
    fs::create_dir_all(&run).unwrap();
    fs::set_permissions(&run, fs::Permissions::from_mode(0o700)).unwrap();
    run
}

/// D8/D11: a drive that opened its pull request records it only in its goal
/// record. The newest turn that holds a `goal.json` names the pull request.
#[test]
fn a_drive_goal_record_names_the_pull_request() {
    use super::live_runs::goal_pr;
    let tmp = tempfile::tempdir().unwrap();
    let run = private_run(tmp.path());
    drive_turn(
        &run,
        "001",
        Some(serde_json::json!({"schema": 1, "summary": "s",
            "guidance_target": "https://github.com/o/r/pull/6"})),
    );
    drive_turn(
        &run,
        "002",
        Some(serde_json::json!({"schema": 1, "summary": "s",
            "guidance_target": "https://github.com/o/r/pull/7"})),
    );
    // The newest turn has not written its goal record yet.
    drive_turn(&run, "003", None);
    let pr = goal_pr(&run).expect("the goal record names a pull request");
    assert_eq!(
        (pr.owner.as_str(), pr.repo.as_str(), pr.number),
        ("o", "r", 7)
    );
}

#[test]
fn a_goal_record_without_a_valid_target_names_nothing() {
    use super::live_runs::goal_pr;
    let tmp = tempfile::tempdir().unwrap();
    let run = private_run(tmp.path());
    assert!(goal_pr(&run).is_none(), "no autodrive-state");
    drive_turn(
        &run,
        "001",
        Some(serde_json::json!({"schema": 1, "summary": "s"})),
    );
    assert!(goal_pr(&run).is_none(), "no guidance_target");
    drive_turn(
        &run,
        "002",
        Some(serde_json::json!({"guidance_target": "https://example.com/o/r/pull/7"})),
    );
    assert!(goal_pr(&run).is_none(), "not a pull request URL");
    // The newest record decides: an older turn's target is not used.
    drive_turn(
        &run,
        "003",
        Some(serde_json::json!({"guidance_target": "https://github.com/o/r/pull/7"})),
    );
    drive_turn(
        &run,
        "004",
        Some(serde_json::json!({"guidance_target": null})),
    );
    assert!(goal_pr(&run).is_none(), "the newest record names nothing");
}

#[test]
fn a_fifo_planted_as_goal_json_is_refused_without_blocking() {
    use super::live_runs::goal_pr;
    let tmp = tempfile::tempdir().unwrap();
    let run = private_run(tmp.path());
    drive_turn(&run, "001", None);
    let path = run.join("autodrive-state/turns/001/goal.json");
    let made = std::process::Command::new("mkfifo")
        .args(["-m", "600"])
        .arg(&path)
        .status()
        .unwrap();
    assert!(made.success());
    assert!(goal_pr(&run).is_none());
}

#[test]
fn an_untrusted_goal_record_is_not_read() {
    use super::live_runs::goal_pr;
    let tmp = tempfile::tempdir().unwrap();
    let run = private_run(tmp.path());
    let goal = serde_json::json!({"guidance_target": "https://github.com/o/r/pull/7"});
    drive_turn(&run, "001", Some(goal.clone()));
    let path = run.join("autodrive-state/turns/001/goal.json");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o622)).unwrap();
    assert!(goal_pr(&run).is_none(), "group-writable goal.json");
    fs::remove_file(&path).unwrap();
    let elsewhere = tmp.path().join("planted.json");
    fs::write(&elsewhere, goal.to_string()).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &path).unwrap();
    assert!(goal_pr(&run).is_none(), "goal.json is a link");
    let state = run.join("autodrive-state");
    fs::set_permissions(&state, fs::Permissions::from_mode(0o777)).unwrap();
    assert!(goal_pr(&run).is_none(), "world-writable state folder");
}
