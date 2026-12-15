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
