//! Finding 2: an earlier step may word the question differently in each
//! attempt. The await step is still the same pause, so its recorded answer is
//! found and the run finishes.
//!
//! The real runner runs the real `await-answer.yaml`. The question is
//! answered by `recipe guide`. Nothing sleeps, polls or reads a clock.

#![cfg(target_os = "linux")]

use std::fs;
use std::path::PathBuf;

use serde_json::Value;

use crate::issue_3129_goal_loop::support::{Harness, describe};
use crate::issue_3931_await_answer::fixture::PAUSED;

const VARYING: &str = r#"name: "issue-3951-varying-question"
version: "1.0.0"
context:
  log: ""
  n: ""
  await_result: ""
steps:
  - id: "count"
    type: "bash"
    command: |
      printf 'attempt\n' >> "$RECIPE_VAR_log.attempts"
      echo $(( $(wc -l < "$RECIPE_VAR_log.attempts") ))
    output: "n"
  - id: "ask"
    type: "recipe"
    recipe: "await-answer"
    context:
      event_kind: "question"
      question: "Attempt {{n}}: go on?"
      resume_step: "ask"
    output: "answer"
  - id: "done"
    type: "bash"
    command: |
      printf 'done after attempt %s\n' "$RECIPE_VAR_n" >> "$RECIPE_VAR_log.done"
"#;

#[test]
fn a_question_worded_differently_in_each_attempt_is_answered_once() {
    let h = Harness::new();
    fs::write(
        h.bundle_root
            .join("amplifier-bundle/recipes/issue-3951-varying-question.yaml"),
        VARYING,
    )
    .unwrap();
    let log = h.base.join("log");
    let done = h.base.join("log.done");
    let out = h
        .command(&[
            "recipe",
            "run",
            "issue-3951-varying-question",
            "-c",
            &format!("log={}", log.display()),
            "--format",
            "json",
            "-w",
            h.repo.to_str().unwrap(),
            "--no-detach",
        ])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(PAUSED), "{}", describe(&out));
    let dirs: Vec<PathBuf> = fs::read_dir(h.work.join("runs"))
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.join("run.json").is_file())
        .collect();
    assert_eq!(dirs.len(), 1, "one run folder: {dirs:?}");
    let dir = &dirs[0];
    let record: Value = serde_json::from_slice(&fs::read(dir.join("await.json")).unwrap()).unwrap();
    assert_eq!(record["question"], "Attempt 1: go on?", "{record}");
    assert!(!done.exists());

    let id = dir.file_name().unwrap().to_str().unwrap();
    let mut guide = h
        .command(&["recipe", "guide", id, "-"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    std::io::Write::write_all(&mut guide.stdin.take().unwrap(), b"Yes, go on.").unwrap();
    let guide = guide.wait_with_output().unwrap();
    assert!(guide.status.success(), "{}", describe(&guide));

    let out = h
        .command(&["recipe", "resume", id, "--json"])
        .env(
            "RECIPE_RUNNER_RS_PATH",
            crate::issue_2539_step_recovery_fixture::real_runner(),
        )
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", describe(&out));
    assert!(!dir.join("await.json").exists(), "it did not pause again");
    assert_eq!(
        fs::read_to_string(&done).unwrap(),
        "done after attempt 2\n",
        "the last step ran once"
    );
}
