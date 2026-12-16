//! #3592: a goal turn asks `prepare-worktree` for a fresh branch.
//!
//! The build goal tool is run as the shared loop runs it, against a bare
//! origin that git reaches through `insteadOf`, with a private `HOME` and
//! with `AMPLIHACK_HOME` and `CODEX_HOME` unset. Results are read from refs,
//! branch configuration, `identity.json` and the next reading.

#![cfg(target_os = "linux")]

use super::tools::{World, git, text};
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const ORIGIN_URL: &str = "git@github.com:o/r.git";
const RUN_BRANCH: &str = "feat/issue-463-widget";

struct Setup {
    w: World,
    origin: PathBuf,
    state: PathBuf,
    worktree: PathBuf,
}

/// A run whose worktree is on `RUN_BRANCH`. That branch is pushed, and the
/// base on origin has moved on since the launch checkout last read it.
fn setup() -> Setup {
    let w = World::new();
    let origin = w.base.join("origin.git");
    fs::create_dir_all(&origin).unwrap();
    git(&origin, &["init", "-q", "--bare", "-b", "main"]);
    git(
        &w.repo,
        &[
            "config",
            &format!("url.{}.insteadOf", origin.display()),
            ORIGIN_URL,
        ],
    );
    git(&w.repo, &["push", "-q", "origin", "main"]);
    let worktree = w.repo.join("worktrees").join(RUN_BRANCH);
    git(
        &w.repo,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            RUN_BRANCH,
            worktree.to_str().unwrap(),
            "main",
        ],
    );
    fs::write(worktree.join("part-one.txt"), "one\n").unwrap();
    git(&worktree, &["add", "part-one.txt"]);
    git(&worktree, &["commit", "-qm", "part one"]);
    git(&worktree, &["push", "-q", "-u", "origin", RUN_BRANCH]);
    // The base moves on from another clone.
    let other = w.base.join("other");
    git(
        &w.base,
        &[
            "clone",
            "-q",
            origin.to_str().unwrap(),
            other.to_str().unwrap(),
        ],
    );
    fs::write(other.join("later.txt"), "later\n").unwrap();
    git(&other, &["add", "later.txt"]);
    git(&other, &["commit", "-qm", "later work on main"]);
    git(&other, &["push", "-q", "origin", "main"]);
    w.prs(&json!([]));
    let state = w.base.join("state");
    fs::create_dir_all(&state).unwrap();
    Setup {
        w,
        origin,
        state,
        worktree,
    }
}

fn cmd(s: &Setup, args: &[&str]) -> Command {
    let setup_json = json!({
        "worktree_path": s.worktree,
        "branch_name": RUN_BRANCH,
        "base_branch": "main",
    });
    let mut c = s.w.tool("autodrive_build_goal.sh", &s.w.repo);
    c.args(args)
        .env("AUTODRIVE_GOAL_CONTRACT", "1")
        .env("AUTODRIVE_STATE_DIR", &s.state)
        .env("RECIPE_VAR_repo_path", &s.w.repo)
        .env("RECIPE_VAR_base_branch", "main")
        .env("RECIPE_VAR_worktree_setup", setup_json.to_string())
        .env("RECIPE_VAR_task_description", "Build the widget, part two.")
        .env_remove("AMPLIHACK_HOME")
        .env_remove("CODEX_HOME");
    c
}

fn turn(s: &Setup, name: &str) -> PathBuf {
    let dir = s.state.join("turns").join(name);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// One `prepare-worktree` action with `args`; returns its result.json.
fn prepare(s: &Setup, name: &str, args: &Value) -> Value {
    let dir = turn(s, name);
    fs::write(
        dir.join("decision.json"),
        json!({"action": "prepare-worktree", "args": args}).to_string(),
    )
    .unwrap();
    let out = cmd(s, &["act", "prepare-worktree", dir.to_str().unwrap()])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    serde_json::from_str(&fs::read_to_string(dir.join("result.json")).unwrap()).unwrap()
}

fn origin_ref(s: &Setup, branch: &str) -> String {
    git(
        &s.origin,
        &[
            "for-each-ref",
            "--format=%(objectname)",
            &format!("refs/heads/{branch}"),
        ],
    )
}

fn config(dir: &Path, key: &str) -> Option<String> {
    let out = amplihack_git::command_in(dir)
        .args(["config", "--get", key])
        .output()
        .unwrap();
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

fn identity(s: &Setup) -> Value {
    serde_json::from_str(&fs::read_to_string(s.state.join("identity.json")).unwrap()).unwrap()
}

/// The worktree's branch, checked to be new, at the base and without an
/// upstream, with the earlier branch as it was locally and on origin.
fn assert_fresh(s: &Setup, earlier_local: &str, earlier_pushed: &str) -> String {
    let head = git(&s.worktree, &["symbolic-ref", "--short", "HEAD"]);
    assert_ne!(head, RUN_BRANCH, "the worktree is on a new branch");
    assert_eq!(
        git(&s.worktree, &["rev-parse", "HEAD"]),
        origin_ref(s, "main"),
        "the new branch starts at the base as origin has it"
    );
    assert_eq!(config(&s.worktree, &format!("branch.{head}.merge")), None);
    assert_eq!(config(&s.worktree, &format!("branch.{head}.remote")), None);
    assert_eq!(origin_ref(s, &head), "", "the new name is free on origin");
    assert_eq!(
        git(
            &s.w.repo,
            &["rev-parse", &format!("refs/heads/{RUN_BRANCH}")]
        ),
        earlier_local
    );
    assert_eq!(origin_ref(s, RUN_BRANCH), earlier_pushed);
    head
}

#[test]
fn a_fresh_branch_starts_at_the_base_and_is_recorded_as_the_runs_branch() {
    let s = setup();
    let earlier_local = git(&s.worktree, &["rev-parse", "HEAD"]);
    let earlier_pushed = origin_ref(&s, RUN_BRANCH);

    let r = prepare(&s, "0001", &json!({"fresh": true}));
    assert_eq!(r["outcome"], "ready", "{r}");
    let head = assert_fresh(&s, &earlier_local, &earlier_pushed);

    // The loop's record: the new branch, and the one it replaced.
    let id = identity(&s);
    assert_eq!(id["branch"].as_str(), Some(head.as_str()), "{id}");
    assert_eq!(id["previous_branch"], RUN_BRANCH, "{id}");
    assert_eq!(
        id["worktree"].as_str(),
        Some(s.worktree.to_str().unwrap()),
        "{id}"
    );
    assert_eq!(r["branch"].as_str(), Some(head.as_str()), "{r}");

    // The next turn's reading takes the new branch as the run's branch and
    // its worktree as usable.
    let next = turn(&s, "0002");
    let out = cmd(&s, &["read", next.to_str().unwrap()]).output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    let g: Value =
        serde_json::from_str(&fs::read_to_string(next.join("goal.json")).unwrap()).unwrap();
    assert_eq!(g["run"]["branch"].as_str(), Some(head.as_str()), "{g}");
    assert_eq!(g["run"]["worktree"]["usable"], true, "{g}");
    assert_eq!(g["run"]["pushed_head"], Value::Null, "{g}");
}

#[test]
fn a_wanted_name_that_origin_already_has_is_replaced_by_a_free_one() {
    let s = setup();
    let earlier_local = git(&s.worktree, &["rev-parse", "HEAD"]);
    let earlier_pushed = origin_ref(&s, RUN_BRANCH);
    // A name only origin has: no local branch and no tracking ref for it.
    git(
        &s.origin,
        &["update-ref", "refs/heads/feat/taken", &earlier_pushed],
    );

    let r = prepare(&s, "0001", &json!({"fresh": true, "branch": "feat/taken"}));
    assert_eq!(r["outcome"], "ready", "{r}");
    let head = assert_fresh(&s, &earlier_local, &earlier_pushed);
    assert_ne!(head, "feat/taken");
    assert_eq!(origin_ref(&s, "feat/taken"), earlier_pushed);
    assert_eq!(identity(&s)["branch"].as_str(), Some(head.as_str()));
}

#[test]
fn a_wanted_name_that_is_free_is_used() {
    let s = setup();
    let earlier_local = git(&s.worktree, &["rev-parse", "HEAD"]);
    let earlier_pushed = origin_ref(&s, RUN_BRANCH);

    let r = prepare(
        &s,
        "0001",
        &json!({"fresh": true, "branch": "feat/part-two"}),
    );
    assert_eq!(r["outcome"], "ready", "{r}");
    let head = assert_fresh(&s, &earlier_local, &earlier_pushed);
    assert_eq!(head, "feat/part-two");
    assert_eq!(identity(&s)["branch"], "feat/part-two");
}

/// A switch that git declines leaves the worktree, its changes and the
/// loop's record as they were, and the action still ends with a result.
#[test]
fn a_declined_switch_changes_nothing() {
    let s = setup();
    // later.txt exists on the base; an untracked file of that name blocks it.
    fs::write(s.worktree.join("later.txt"), "mine\n").unwrap();
    let before = git(&s.worktree, &["rev-parse", "HEAD"]);

    let r = prepare(&s, "0001", &json!({"fresh": true}));
    assert_eq!(r["outcome"], "failed", "{r}");
    assert_eq!(
        git(&s.worktree, &["symbolic-ref", "--short", "HEAD"]),
        RUN_BRANCH
    );
    assert_eq!(git(&s.worktree, &["rev-parse", "HEAD"]), before);
    assert_eq!(
        fs::read_to_string(s.worktree.join("later.txt")).unwrap(),
        "mine\n"
    );
    assert!(!s.state.join("identity.json").exists());
}

// #2626: the build agent pushes from this worktree with plain git, so
// prepare-worktree installs the repository's hooks there and refuses a
// worktree that still lacks them.

/// A stand-in `pre-commit`: `install` writes a pre-commit and a pre-push hook
/// into git's hooks folder, or fails when `works` is false.
fn stub_pre_commit(s: &Setup, works: bool) {
    let body = if works {
        "#!/usr/bin/env bash\n[ \"$1\" = install ] || exit 2\n\
         d=\"$(git rev-parse --path-format=absolute --git-path hooks)\"; mkdir -p \"$d\"\n\
         for t in pre-commit pre-push; do printf '#!/bin/sh\\nexit 0\\n' > \"$d/$t\"; chmod +x \"$d/$t\"; done\n"
    } else {
        "#!/usr/bin/env bash\necho 'stand-in pre-commit: install failed' >&2\nexit 1\n"
    };
    crate::support::exec_stub::write_executable(&s.w.bin.join("pre-commit"), body, 0o755);
}

/// The run's worktree, with a committed .pre-commit-config.yaml and no hooks.
fn with_hooks_config(s: &Setup) -> PathBuf {
    fs::write(s.worktree.join(".pre-commit-config.yaml"), "repos: []\n").unwrap();
    git(&s.worktree, &["add", ".pre-commit-config.yaml"]);
    git(&s.worktree, &["commit", "-qm", "hooks config"]);
    let hooks = PathBuf::from(git(
        &s.worktree,
        &["rev-parse", "--path-format=absolute", "--git-path", "hooks"],
    ));
    for h in ["pre-commit", "pre-push"] {
        assert!(!hooks.join(h).exists(), "the fixture starts without {h}");
    }
    hooks
}

#[test]
fn prepare_worktree_installs_the_repository_hooks_in_the_runs_worktree() {
    let s = setup();
    let hooks = with_hooks_config(&s);
    stub_pre_commit(&s, true);

    let r = prepare(&s, "0001", &json!({}));
    assert_eq!(r["outcome"], "ready", "{r}");
    for h in ["pre-commit", "pre-push"] {
        assert!(
            hooks.join(h).is_file(),
            "prepare-worktree installed no {h} hook: {r}"
        );
    }
}

#[test]
fn prepare_worktree_refuses_a_worktree_whose_hooks_cannot_be_installed() {
    let s = setup();
    let hooks = with_hooks_config(&s);
    stub_pre_commit(&s, false);

    let r = prepare(&s, "0001", &json!({}));
    assert_eq!(r["outcome"], "failed", "{r}");
    let summary = r["summary"].as_str().unwrap_or_default();
    assert!(
        summary.contains("hooks missing or not executable: pre-commit pre-push")
            && summary.contains("pre-commit install --allow-missing-config --hook-type pre-commit --hook-type pre-push"),
        "the refusal names the missing hooks: {r}"
    );
    assert!(!hooks.join("pre-push").exists());
}

#[test]
fn a_fresh_branch_is_refused_while_the_worktree_lacks_the_hooks() {
    let s = setup();
    with_hooks_config(&s);
    stub_pre_commit(&s, false);
    let before = git(&s.worktree, &["rev-parse", "HEAD"]);

    let r = prepare(&s, "0001", &json!({"fresh": true}));
    assert_eq!(r["outcome"], "failed", "{r}");
    assert!(
        r["summary"]
            .as_str()
            .is_some_and(|t| t.contains("no fresh branch was made")
                && t.contains("hooks missing or not executable: pre-commit pre-push")),
        "{r}"
    );
    assert_eq!(
        git(&s.worktree, &["symbolic-ref", "--short", "HEAD"]),
        RUN_BRANCH
    );
    assert_eq!(git(&s.worktree, &["rev-parse", "HEAD"]), before);
    assert!(!s.state.join("identity.json").exists());
}
