//! An agent step of a drive fails while its pull request is open. The
//! recipe runner starts no step after a failed one, so `recipe run` pauses
//! the run itself: a `question` record, exit 86. Once the operator answers,
//! `recipe resume` starts the same run again and it reaches its end.
//! Runs the real drive recipe with the goal-loop harness.

#![cfg(target_os = "linux")]

use crate::issue_3129_goal_loop::support::{Harness, PR_URL, STUB_AGENT, describe};
use crate::support::exec_stub::write_executable;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};

fn read_json(path: &Path) -> Value {
    let raw = fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&raw).unwrap()
}

/// The run folders whose run.json names `recipe`.
fn run_dirs(h: &Harness, recipe: &str) -> Vec<PathBuf> {
    fs::read_dir(h.work.join("runs"))
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.join("run.json").is_file() && read_json(&p.join("run.json"))["recipe"] == recipe
        })
        .collect()
}

/// A harness whose agent fails (exit 3) while `$STUB_LOG/agent-fails`
/// exists, and is the goal-loop stub agent otherwise.
fn failing_agent_harness() -> Harness {
    let h = Harness::new();
    write_executable(&h.bin.join("claude.stub"), STUB_AGENT, 0o755);
    write_executable(
        &h.bin.join("claude"),
        "#!/usr/bin/env bash\n\
         if [ \"${1:-}\" != --version ] && [ -e \"$STUB_LOG/agent-fails\" ]; then\n\
         \x20 echo 'the agent failed' >&2; exit 3\n\
         fi\n\
         exec \"$(dirname \"$0\")/claude.stub\" \"$@\"\n",
        0o755,
    );
    fs::write(h.base.join("agent-fails"), "").unwrap();
    h
}

/// The pull request as a URL: the harness origin is not on github.com, so
/// a bare number names no repository.
const PR_INPUT: &str = "pr_url=https://github.com/o/r/pull/7";

fn resume(h: &Harness, run_id: &str) -> std::process::Output {
    let mut c = h.command(&["recipe", "resume", run_id, "--json"]);
    c.env(
        "RECIPE_RUNNER_RS_PATH",
        crate::issue_2539_step_recovery_fixture::real_runner(),
    );
    c.output().expect("amplihack recipe resume")
}

#[test]
fn a_failed_agent_step_with_the_pull_request_open_pauses_and_resumes() {
    let h = failing_agent_harness();
    h.policy(
        r#"
echo '{"action":"ready","args":{"text":"Ready. Merging is off."},"why":"Merging is off."}'
"#,
    );
    // The agent fails, so the build stage's first agent step fails.
    let out = h.drive("auto-drive-to-merge", &["no_merge=true", PR_INPUT]);
    assert_eq!(out.status.code(), Some(86), "{}", describe(&out));
    // Issue #3951: the last final log pointer says paused, as the exit does.
    let pointer: Value = String::from_utf8_lossy(&out.stderr)
        .lines()
        .filter_map(|l| l.strip_prefix("amplihack.recipe.log_pointer "))
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .rfind(|v| v["event"] == "final" && v["recipe_name"] == "auto-drive-to-merge")
        .expect("a final log pointer");
    assert_eq!(pointer["status"], "paused", "{pointer}");
    assert_eq!(pointer["exit_code"], 86, "{pointer}");

    let dirs = run_dirs(&h, "auto-drive-to-merge");
    assert_eq!(dirs.len(), 1, "{dirs:?}");
    let run = &dirs[0];
    let record = read_json(&run.join("await.json"));
    assert_eq!(record["event"]["kind"], "question");
    assert_eq!(record["target"], PR_URL);
    assert!(!record["step"].as_str().unwrap().is_empty(), "{record}");
    assert_eq!(read_json(&run.join("run.json"))["outcome"], "paused");
    assert!(
        h.turns().is_empty(),
        "the goal loop never started: {:?}",
        h.turns()
    );

    // Before an answer, a resume starts nothing.
    let run_id = run.file_name().unwrap().to_str().unwrap().to_string();
    let early = resume(&h, &run_id);
    assert_eq!(early.status.code(), Some(86), "{}", describe(&early));
    assert!(run.join("await.json").is_file());

    // The operator answers on the pull request and the agent works again.
    fs::remove_file(h.base.join("agent-fails")).unwrap();
    h.guide("The agent is fixed. Go on.");
    let resumed = resume(&h, &run_id);
    assert!(resumed.status.success(), "{}", describe(&resumed));
    assert_eq!(run_dirs(&h, "auto-drive-to-merge"), dirs, "same run id");
    assert!(!run.join("await.json").exists());
    assert_eq!(h.loop_end()["end"], "ready", "{}", h.loop_end());
    assert_eq!(read_json(&run.join("run.json"))["outcome"], "handoff");

    // What the reference says of a resume ("Steps run again on resume"):
    // durable recovery carries nothing over from a paused attempt, so the
    // resumed drive starts from its first step and a step that completed
    // before the failure runs again. It adopts the named pull request
    // rather than opening another.
    let stderr = String::from_utf8_lossy(&resumed.stderr);
    assert!(
        stderr.contains("recipe recovery: fresh"),
        "no replay: {}",
        describe(&resumed)
    );
    let stdout = String::from_utf8_lossy(&resumed.stdout);
    assert!(
        stdout.contains("[completed] step-01-build-preflight"),
        "the completed preflight ran again: {}",
        describe(&resumed)
    );
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("step-01-build-preflight")
            || String::from_utf8_lossy(&out.stderr).contains("step-01-build-preflight"),
        "the first attempt ran the preflight too: {}",
        describe(&out)
    );
    assert!(
        !h.calls().iter().any(|c| c.starts_with("pr create")),
        "no second pull request: {:?}",
        h.calls()
    );
}

#[test]
fn a_failed_step_of_a_merged_pull_request_does_not_pause() {
    let h = failing_agent_harness();
    fs::write(h.gh.join("merged"), "").unwrap();
    let out = h.drive("auto-drive-to-merge", &["no_merge=true", PR_INPUT]);
    assert_ne!(out.status.code(), Some(86), "{}", describe(&out));
    assert!(!out.status.success(), "{}", describe(&out));
    for run in run_dirs(&h, "auto-drive-to-merge") {
        assert!(!run.join("await.json").exists());
    }
}

/// A failed-step pause names its pull request in `pr_end`, as the goal
/// loop's pauses do. The owner merges it by hand and gives no guidance: the
/// merge wakes the run, and the resumed run, whose build stage reads the
/// pull request merged, closes the run as merged.
#[test]
fn a_failed_step_pause_wakes_when_its_pull_request_is_merged_by_hand() {
    let h = failing_agent_harness();
    // The drive's reading makes the pull request's worktree, and the origin
    // accepts the deletion of a merged head branch, as GitHub does.
    crate::issue_3129_goal_loop::support::git(&h.repo, &["checkout", "-q", "main"]);
    crate::issue_3129_goal_loop::support::git(
        &h.origin,
        &["config", "receive.denyDeletes", "false"],
    );
    let out = h.drive("auto-drive-to-merge", &["no_merge=true", PR_INPUT]);
    assert_eq!(out.status.code(), Some(86), "{}", describe(&out));
    let dirs = run_dirs(&h, "auto-drive-to-merge");
    assert_eq!(dirs.len(), 1, "{dirs:?}");
    let run = &dirs[0];
    let record = read_json(&run.join("await.json"));
    assert_eq!(record["event"]["params"]["pr_end"], PR_URL, "{record}");
    let run_id = run.file_name().unwrap().to_str().unwrap().to_string();

    // The pull request is open and no guidance came: the run stays paused.
    let early = resume(&h, &run_id);
    assert_eq!(early.status.code(), Some(86), "{}", describe(&early));
    assert!(run.join("await.json").is_file());

    fs::write(h.gh.join("merged"), "").unwrap();
    fs::remove_file(h.base.join("agent-fails")).unwrap();
    fs::write(
        h.base.join("default-reply.sh"),
        super::drive_end::MERGED_AT_ENTRY,
    )
    .unwrap();
    let resumed = resume(&h, &run_id);
    assert!(resumed.status.success(), "{}", describe(&resumed));
    let first: Value =
        serde_json::from_slice(resumed.stdout.split(|b| *b == b'\n').next().unwrap())
            .unwrap_or_else(|e| panic!("{e}: {}", describe(&resumed)));
    assert_eq!(first["event"], "occurred", "{first}");
    assert!(!run.join("await.json").exists());
    assert_eq!(read_json(&run.join("run.json"))["outcome"], "merged");
}
