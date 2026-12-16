//! Issue #3931: `recipe close-run` removes what a merged or closed run owns,
//! keeps work that is not safe elsewhere, and closes the run record.

use super::*;

fn git(dir: &Path, args: &[&str]) {
    let out = amplihack_git::command_in(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("HOME", dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// A main checkout with a bare `origin`, a run folder, and a worktree on
/// `branch` with one pushed commit, recorded in the run's `owned-paths`.
struct Fixture {
    _tmp: tempfile::TempDir,
    main: PathBuf,
    worktree: PathBuf,
    run_dir: PathBuf,
}

fn fixture(branch: &str, push: bool) -> Fixture {
    let tmp = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(tmp.path()).unwrap();
    let origin = root.join("origin.git");
    let main = root.join("main");
    fs::create_dir_all(&main).unwrap();
    git(&root, &["init", "-q", "--bare", origin.to_str().unwrap()]);
    git(&main, &["init", "-q", "-b", "main"]);
    git(&main, &["commit", "-q", "--allow-empty", "-m", "base"]);
    git(
        &main,
        &["remote", "add", "origin", origin.to_str().unwrap()],
    );
    git(&main, &["push", "-q", "origin", "main"]);
    let worktree = root.join("wt");
    git(
        &main,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            branch,
            worktree.to_str().unwrap(),
        ],
    );
    git(&worktree, &["commit", "-q", "--allow-empty", "-m", "work"]);
    if push {
        git(&worktree, &["push", "-q", "-u", "origin", branch]);
    }
    let run_dir = root.join("runs").join("run-1");
    fs::create_dir_all(&run_dir).unwrap();
    fs::write(
        run_dir.join(RUN_JSON),
        r#"{"schema_version":1,"run_id":"run-1","outcome":"paused","ended_at":null}"#,
    )
    .unwrap();
    fs::write(
        run_dir.join(OWNED_PATHS),
        format!("worktree\t{}\t{branch}\n", worktree.display()),
    )
    .unwrap();
    fs::write(run_dir.join("await.json"), "{}").unwrap();
    Fixture {
        _tmp: tmp,
        main,
        worktree,
        run_dir,
    }
}

fn request<'a>(f: &'a Fixture, outcome: &'a str) -> CloseRequest<'a> {
    CloseRequest {
        run_dir: &f.run_dir,
        run_id: "run-1",
        outcome,
        pr: None,
        write_run_json: true,
    }
}

fn branch_exists(main: &Path, branch: &str) -> bool {
    amplihack_git::command_in(main)
        .args([
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("refs/heads/{branch}"),
        ])
        .stdout(std::process::Stdio::null())
        .status()
        .unwrap()
        .success()
}

#[test]
fn merged_removes_the_pushed_worktree_and_branch_and_closes_the_run() {
    let f = fixture("feat/x", true);
    let entry = close_run(&request(&f, "merged")).unwrap();
    assert!(!f.worktree.exists());
    assert!(!branch_exists(&f.main, "feat/x"));
    // No pull request was named, so the remote head branch is kept.
    let skipped = entry["skipped"].as_array().unwrap();
    assert!(skipped.iter().any(|s| s["kind"] == "remote-branch"));
    assert_eq!(entry["closed"]["outcome"], "merged");
    assert!(!f.run_dir.join("await.json").exists());
    let report = RunReport::read(&f.run_dir).unwrap();
    assert_eq!(report.outcome, "merged");
    assert!(report.ended_at.is_some());
    assert_eq!(closed_outcome(&f.run_dir).as_deref(), Some("merged"));
}

#[test]
fn a_worktree_with_unpushed_commits_is_kept() {
    let f = fixture("feat/y", false);
    let entry = close_run(&request(&f, "closed")).unwrap();
    assert!(f.worktree.exists());
    assert!(branch_exists(&f.main, "feat/y"));
    let skipped = entry["skipped"].as_array().unwrap();
    assert!(skipped.iter().any(|s| s["kind"] == "run-worktree"));
    assert_eq!(RunReport::read(&f.run_dir).unwrap().outcome, "closed");
}

#[test]
fn a_worktree_with_uncommitted_changes_is_kept() {
    let f = fixture("feat/z", true);
    fs::write(f.worktree.join("draft.txt"), "x").unwrap();
    close_run(&request(&f, "merged")).unwrap();
    assert!(f.worktree.exists());
    assert!(branch_exists(&f.main, "feat/z"));
}

#[test]
fn launcher_session_files_alone_do_not_keep_a_worktree() {
    let f = fixture("feat/r", true);
    fs::create_dir_all(f.worktree.join(".claude/runtime")).unwrap();
    fs::write(f.worktree.join(".claude/runtime/sessions.jsonl"), "{}").unwrap();
    close_run(&request(&f, "merged")).unwrap();
    assert!(!f.worktree.exists());
    assert!(!branch_exists(&f.main, "feat/r"));
}

#[test]
fn launcher_session_files_beside_other_work_keep_everything() {
    let f = fixture("feat/w", true);
    fs::create_dir_all(f.worktree.join(".claude/runtime")).unwrap();
    let session = f.worktree.join(".claude/runtime/sessions.jsonl");
    fs::write(&session, "{}").unwrap();
    fs::write(f.worktree.join("notes.txt"), "x").unwrap();
    close_run(&request(&f, "merged")).unwrap();
    assert!(f.worktree.exists());
    assert!(session.exists(), "nothing is removed from a kept worktree");
}

#[test]
fn a_symlinked_runtime_folder_is_not_followed() {
    let f = fixture("feat/l", true);
    let outside = f.main.parent().unwrap().join("outside");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("keep.txt"), "x").unwrap();
    fs::create_dir_all(f.worktree.join(".claude")).unwrap();
    std::os::unix::fs::symlink(&outside, f.worktree.join(".claude/runtime")).unwrap();
    close_run(&request(&f, "merged")).unwrap();
    assert!(outside.join("keep.txt").exists());
    assert!(f.worktree.exists());
}

#[test]
fn handoff_removes_nothing_and_closes_the_record() {
    let f = fixture("feat/h", true);
    let entry = close_run(&request(&f, "handoff")).unwrap();
    assert!(f.worktree.exists());
    assert!(branch_exists(&f.main, "feat/h"));
    assert_eq!(entry["removed"].as_array().unwrap().len(), 0);
    assert!(!f.run_dir.join("await.json").exists());
    assert_eq!(RunReport::read(&f.run_dir).unwrap().outcome, "handoff");
}

#[test]
fn a_run_closed_from_its_own_step_leaves_run_json_to_the_runner() {
    let f = fixture("feat/o", true);
    let mut req = request(&f, "handoff");
    req.write_run_json = false;
    close_run(&req).unwrap();
    assert_eq!(RunReport::read(&f.run_dir).unwrap().outcome, "paused");
    assert_eq!(closed_outcome(&f.run_dir).as_deref(), Some("handoff"));
}

#[test]
fn an_unknown_outcome_is_refused_before_anything_changes() {
    let f = fixture("feat/u", true);
    assert!(close_run(&request(&f, "success")).is_err());
    assert!(f.worktree.exists());
    assert!(f.run_dir.join("await.json").exists());
    assert!(closed_outcome(&f.run_dir).is_none());
}

#[test]
fn a_sweep_keeps_the_closed_entry() {
    let f = fixture("feat/s", true);
    close_run(&request(&f, "handoff")).unwrap();
    write_record(&f.run_dir, "run-1", &[]).unwrap();
    assert_eq!(closed_outcome(&f.run_dir).as_deref(), Some("handoff"));
}

#[test]
fn pr_matches_needs_state_head_and_same_repository() {
    let head = PrHead {
        state: "MERGED".into(),
        head_branch: "feat/x".into(),
        head_oid: "abc".into(),
        cross_repository: false,
    };
    assert!(pr_matches(&head, "merged", "feat/x"));
    assert!(!pr_matches(&head, "closed", "feat/x"));
    assert!(!pr_matches(&head, "merged", "feat/other"));
    assert!(!pr_matches(&head, "handoff", "feat/x"));
    let fork = PrHead {
        cross_repository: true,
        ..head
    };
    assert!(!pr_matches(&fork, "merged", "feat/x"));
}

fn rev(dir: &Path, rev: &str) -> String {
    let out = amplihack_git::command_in(dir)
        .args(["rev-parse", "--verify", rev])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn origin_has(f: &Fixture, branch: &str) -> bool {
    branch_exists(&f.main.parent().unwrap().join("origin.git"), branch)
}

/// Closes the fixture's worktree as if `gh` reported the pull request
/// merged with `head_oid` as its head.
fn close_merged_at(
    f: &Fixture,
    branch: &str,
    head_oid: String,
) -> (Vec<RecordItem>, Vec<RecordItem>) {
    let owned = OwnedPath {
        kind: OwnedKind::Worktree,
        path: f.worktree.clone(),
        branch: Some(branch.to_string()),
        target: None,
    };
    let mut req = request(f, "merged");
    req.pr = Some(("o/r".to_string(), 1));
    let head = PrHead {
        state: "MERGED".into(),
        head_branch: branch.into(),
        head_oid,
        cross_repository: false,
    };
    let (mut removed, mut skipped) = (Vec::new(), Vec::new());
    close_worktree(
        &owned,
        branch,
        &req,
        Some(&head),
        &mut removed,
        &mut skipped,
    );
    (removed, skipped)
}

fn kept_remote(skipped: &[RecordItem]) -> bool {
    serde_json::to_value(skipped)
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .any(|s| s["kind"] == "remote-branch")
}

/// At the verified head, the remote branch is deleted under its lease.
#[test]
fn a_worktree_at_the_pull_request_head_deletes_its_remote_branch() {
    let f = fixture("feat/a", true);
    let head = rev(&f.worktree, "HEAD");
    let (_, skipped) = close_merged_at(&f, "feat/a", head);
    assert!(!kept_remote(&skipped));
    assert!(!origin_has(&f, "feat/a"));
}

/// Finding 3: a branch pushed ahead of the pull request head keeps its
/// remote branch, which is the only other copy of the new commit.
#[test]
fn a_branch_ahead_of_the_pull_request_head_keeps_its_remote_branch() {
    let f = fixture("feat/b", true);
    let pr_head = rev(&f.worktree, "HEAD");
    git(
        &f.worktree,
        &["commit", "-q", "--allow-empty", "-m", "after merge"],
    );
    git(&f.worktree, &["push", "-q", "origin", "feat/b"]);
    let (_, skipped) = close_merged_at(&f, "feat/b", pr_head);
    assert!(kept_remote(&skipped));
    assert!(origin_has(&f, "feat/b"));
}

/// Finding 3: when another clone moved the remote branch after the merge,
/// the lease refuses the delete and the branch is kept.
#[test]
fn a_moved_remote_branch_refuses_the_lease_and_is_kept() {
    let f = fixture("feat/c", true);
    let pr_head = rev(&f.worktree, "HEAD");
    let origin = f.main.parent().unwrap().join("origin.git");
    let other = f.main.parent().unwrap().join("other");
    git(
        f.main.parent().unwrap(),
        &[
            "clone",
            "-q",
            "-b",
            "feat/c",
            origin.to_str().unwrap(),
            other.to_str().unwrap(),
        ],
    );
    git(
        &other,
        &["commit", "-q", "--allow-empty", "-m", "elsewhere"],
    );
    git(&other, &["push", "-q", "origin", "feat/c"]);
    let (_, skipped) = close_merged_at(&f, "feat/c", pr_head);
    assert!(kept_remote(&skipped));
    assert!(origin_has(&f, "feat/c"));
}
