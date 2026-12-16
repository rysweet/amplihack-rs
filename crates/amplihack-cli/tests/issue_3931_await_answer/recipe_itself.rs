//! `await-answer.yaml` itself, run by the real recipe runner: it pauses,
//! the event happens, and `recipe resume` starts the same run again. The
//! resumed `await-event` step is given its result back in `await_result`
//! and succeeds without asking again (a fresh ask would mark the answer as
//! already seen and pause for ever). A `question` is answered by a guidance
//! entry; a comment `answer` by a newer comment on the pull request.

#![cfg(target_os = "linux")]

use crate::issue_3129_goal_loop::support::{Harness, PR_URL, describe};
use crate::support::exec_stub::write_executable;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

use super::fixture::PAUSED;

/// The harness `gh`, with a comments listing read from `$GH_STATE`.
const GH_WITH_COMMENTS: &str = r#"#!/usr/bin/env bash
for a in "$@"; do
  case "$a" in */issues/7/comments) exec cat "$GH_STATE/comments.json" ;; esac
done
exec "$(dirname "$0")/gh.harness" "$@"
"#;

fn read_json(path: &Path) -> Value {
    let raw = fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&raw).unwrap()
}

fn run_dir(h: &Harness) -> PathBuf {
    let found: Vec<PathBuf> = fs::read_dir(h.work.join("runs"))
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.join("run.json").is_file())
        .collect();
    assert_eq!(found.len(), 1, "one run folder: {found:?}");
    found.into_iter().next().unwrap()
}

fn run(h: &Harness, kind: &str, params: &str) -> Output {
    let recipe = h
        .bundle_root
        .join("amplifier-bundle/recipes/await-answer.yaml");
    let kind = format!("event_kind={kind}");
    let params = format!("event_params={params}");
    let target = format!("target={PR_URL}");
    h.command(&[
        "recipe",
        "run",
        recipe.to_str().unwrap(),
        "-c",
        &kind,
        "-c",
        &params,
        "-c",
        "question=Go on?",
        "-c",
        &target,
        "--format",
        "json",
        "-w",
        h.repo.to_str().unwrap(),
        "--no-detach",
    ])
    .output()
    .expect("amplihack recipe run")
}

fn resume(h: &Harness, run: &Path) -> Output {
    let id = run.file_name().unwrap().to_str().unwrap();
    h.command(&["recipe", "resume", id, "--json"])
        .env(
            "RECIPE_RUNNER_RS_PATH",
            crate::issue_2539_step_recovery_fixture::real_runner(),
        )
        .output()
        .expect("amplihack recipe resume")
}

/// Runs to the pause, resumes before the event (nothing changes), makes the
/// event happen with `answer`, and resumes the same run to its end.
fn pause_answer_resume(h: &Harness, kind: &str, params: &str, answer: impl FnOnce()) -> Output {
    let out = run(h, kind, params);
    assert_eq!(out.status.code(), Some(PAUSED), "{}", describe(&out));
    let dir = run_dir(h);
    let record = read_json(&dir.join("await.json"));
    assert_eq!(record["event"]["kind"], kind, "{record}");
    assert_eq!(read_json(&dir.join("run.json"))["outcome"], "paused");

    let early = resume(h, &dir);
    assert_eq!(early.status.code(), Some(PAUSED), "{}", describe(&early));
    assert!(dir.join("await.json").is_file());

    answer();
    let done = resume(h, &dir);
    assert!(done.status.success(), "{}", describe(&done));
    assert_eq!(run_dir(h), dir, "the same run");
    assert!(!dir.join("await.json").exists(), "the record is consumed");
    assert_ne!(read_json(&dir.join("run.json"))["outcome"], "paused");
    done
}

#[test]
fn the_await_answer_recipe_pauses_on_a_question_and_resumes_when_it_is_answered() {
    let h = Harness::new();
    let done = pause_answer_resume(&h, "question", "{}", || {
        let o = h.guide("Yes, go on.");
        assert!(o.status.success(), "{}", describe(&o));
    });
    let first: Value = serde_json::from_slice(done.stdout.split(|b| *b == b'\n').next().unwrap())
        .unwrap_or_else(|e| panic!("{e}: {}", describe(&done)));
    assert_eq!(first["event"], "occurred", "{first}");
    assert_eq!(first["kind"], "question", "{first}");
}

#[test]
fn the_await_answer_recipe_pauses_on_a_comment_answer_and_resumes_on_a_newer_comment() {
    let h = Harness::new();
    fs::rename(h.bin.join("gh"), h.bin.join("gh.harness")).unwrap();
    write_executable(&h.bin.join("gh"), GH_WITH_COMMENTS, 0o755);
    let comments = h.gh.join("comments.json");
    fs::write(
        &comments,
        r#"[{"id":40,"body":"status","user":{"login":"a"}}]"#,
    )
    .unwrap();
    let params = format!(r#"{{"comment_on":"{PR_URL}"}}"#);
    let done = pause_answer_resume(&h, "answer", &params, || {
        fs::write(
            &comments,
            r#"[{"id":40,"body":"status","user":{"login":"a"}},{"id":41,"body":"merge it","user":{"login":"b"}}]"#,
        )
        .unwrap();
    });
    let first: Value = serde_json::from_slice(done.stdout.split(|b| *b == b'\n').next().unwrap())
        .unwrap_or_else(|e| panic!("{e}: {}", describe(&done)));
    assert_eq!(first["event"], "occurred", "{first}");
    assert_eq!(first["result"]["comment_id"], 41, "{first}");
}
