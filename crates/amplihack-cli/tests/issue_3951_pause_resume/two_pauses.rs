//! Finding 2: a recipe that calls the await-answer sub-recipe twice pauses
//! at each step for its own event, and finishes once both have happened.
//! One answer never satisfies both steps, and an earlier step in a resumed
//! run returns its recorded answer without pausing again.
//!
//! The real runner runs the real `await-answer.yaml`. An `answer` is a file
//! the test writes; a `question` is answered by `recipe guide`. Nothing
//! sleeps, polls or reads a clock.

#![cfg(target_os = "linux")]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

use serde_json::{Value, json};

use crate::issue_3129_goal_loop::support::{Harness, PR_URL, describe};
use crate::issue_3931_await_answer::fixture::PAUSED;

/// The parent recipe: two await-answer steps, each followed by a step that
/// keeps what it returned, then a step that writes both results.
const TWO_PAUSES: &str = r#"name: "issue-3951-two-pauses"
version: "1.0.0"
context:
  first_kind: "answer"
  first_params: "{}"
  second_kind: "answer"
  second_params: "{}"
  target: ""
  done_file: ""
  first_result: ""
  second_result: ""
  await_result: ""
steps:
  - id: "first"
    type: "recipe"
    recipe: "await-answer"
    context:
      event_kind: "{{first_kind}}"
      event_params: "{{first_params}}"
      question: "First question?"
      target: "{{target}}"
      resume_step: "first"
  - id: "keep-first"
    type: "bash"
    command: |
      printf '%s' "$RECIPE_VAR_await_result"
    output: "first_result"
  - id: "second"
    type: "recipe"
    recipe: "await-answer"
    context:
      event_kind: "{{second_kind}}"
      event_params: "{{second_params}}"
      question: "Second question?"
      target: "{{target}}"
      resume_step: "second"
  - id: "keep-second"
    type: "bash"
    command: |
      printf '%s' "$RECIPE_VAR_await_result"
    output: "second_result"
  - id: "done"
    type: "bash"
    command: |
      printf '%s\n' "$RECIPE_VAR_first_result" > "$RECIPE_VAR_done_file.first"
      printf '%s\n' "$RECIPE_VAR_second_result" > "$RECIPE_VAR_done_file.second"
      printf 'done\n' >> "$RECIPE_VAR_done_file"
"#;

struct Two {
    h: Harness,
    done_file: PathBuf,
}

impl Two {
    fn new() -> Self {
        let h = Harness::new();
        fs::write(
            h.bundle_root
                .join("amplifier-bundle/recipes/issue-3951-two-pauses.yaml"),
            TWO_PAUSES,
        )
        .unwrap();
        let done_file = h.base.join("done.log");
        Self { h, done_file }
    }

    fn run(&self, first: (&str, &str), second: (&str, &str)) -> Output {
        let kv = [
            format!("first_kind={}", first.0),
            format!("first_params={}", first.1),
            format!("second_kind={}", second.0),
            format!("second_params={}", second.1),
            format!("target={PR_URL}"),
            format!("done_file={}", self.done_file.display()),
        ];
        let mut args: Vec<&str> = vec!["recipe", "run", "issue-3951-two-pauses"];
        for v in &kv {
            args.push("-c");
            args.push(v);
        }
        args.extend([
            "--format",
            "json",
            "-w",
            self.h.repo.to_str().unwrap(),
            "--no-detach",
        ]);
        self.h
            .command(&args)
            .output()
            .expect("amplihack recipe run")
    }

    fn resume(&self, dir: &Path) -> Output {
        self.resume_with(dir, &crate::issue_2539_step_recovery_fixture::real_runner())
    }

    fn resume_with(&self, dir: &Path, runner: &Path) -> Output {
        let id = dir.file_name().unwrap().to_str().unwrap();
        self.h
            .command(&["recipe", "resume", id, "--json"])
            .env("RECIPE_RUNNER_RS_PATH", runner)
            .output()
            .expect("amplihack recipe resume")
    }

    fn run_dir(&self) -> PathBuf {
        let found: Vec<PathBuf> = fs::read_dir(self.h.work.join("runs"))
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.join("run.json").is_file())
            .collect();
        assert_eq!(found.len(), 1, "one run folder: {found:?}");
        found.into_iter().next().unwrap()
    }

    /// What the await step `name` returned, as the last step saw it.
    fn result(&self, name: &str) -> Value {
        read_json(&PathBuf::from(format!(
            "{}.{name}",
            self.done_file.display()
        )))
    }

    fn done(&self) -> usize {
        fs::read_to_string(&self.done_file)
            .map(|s| s.lines().count())
            .unwrap_or(0)
    }
}

fn read_json(path: &Path) -> Value {
    let raw = fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&raw).unwrap_or_else(|e| panic!("{}: {e}: {raw}", path.display()))
}

fn attempts(dir: &Path) -> usize {
    read_json(&dir.join("run.json"))["attempts"]
        .as_array()
        .map_or(0, Vec::len)
}

/// The run is paused at `step`, waiting for `kind`.
fn assert_paused_at(t: &Two, dir: &Path, out: &Output, step: &str, kind: &str) {
    assert_eq!(out.status.code(), Some(PAUSED), "{}", describe(out));
    let record = read_json(&dir.join("await.json"));
    assert_eq!(record["step"], step, "{record}\n{}", describe(out));
    assert_eq!(record["event"]["kind"], kind, "{record}");
    assert_eq!(read_json(&dir.join("run.json"))["outcome"], "paused");
    assert_eq!(t.done(), 0, "the run did not finish: {}", describe(out));
}

/// A resume before the event exits 86 and starts nothing.
fn assert_not_yet(t: &Two, dir: &Path) {
    let before = fs::read(dir.join("await.json")).unwrap();
    let n = attempts(dir);
    let o = t.resume(dir);
    assert_eq!(o.status.code(), Some(PAUSED), "{}", describe(&o));
    let first: Value = serde_json::from_str(String::from_utf8_lossy(&o.stdout).trim())
        .unwrap_or_else(|e| panic!("{e}: {}", describe(&o)));
    assert_eq!(first["event"], "not-yet", "{first}");
    assert_eq!(fs::read(dir.join("await.json")).unwrap(), before);
    assert_eq!(attempts(dir), n, "nothing started");
    assert_eq!(t.done(), 0);
}

/// The await step `step` returned the answer of its own pause: for an
/// `answer`, the text of its file; for a `question`, a guidance entry.
fn assert_returned(t: &Two, step: &str, kind: &str, text: Option<&str>) {
    let value = t.result(step);
    assert_eq!(value["event"], "occurred", "{value}");
    assert_eq!(value["kind"], kind, "{value}");
    assert_eq!(value["for"]["step"], step, "{value}");
    match text {
        Some(text) => assert_eq!(value["result"]["text"], text, "{value}"),
        None => assert!(value["result"]["entry"].is_string(), "{value}"),
    }
}

/// Runs the parent recipe through both pauses. `event1` and `event2` make
/// the two events happen; `after1` runs once the first resume paused again.
fn two_pauses(
    t: &Two,
    first: (&str, &str),
    second: (&str, &str),
    event1: impl FnOnce(),
    after1: impl FnOnce(),
    event2: impl FnOnce(),
) {
    let out = t.run(first, second);
    let dir = t.run_dir();
    assert_paused_at(t, &dir, &out, "first", first.0);
    assert_not_yet(t, &dir);

    event1();
    let out = t.resume(&dir);
    assert_paused_at(t, &dir, &out, "second", second.0);
    assert_eq!(t.run_dir(), dir, "the same run");
    after1();
    assert_not_yet(t, &dir);

    event2();
    let out = t.resume(&dir);
    assert!(out.status.success(), "{}", describe(&out));
    assert_eq!(t.run_dir(), dir, "the same run");
    assert!(!dir.join("await.json").exists(), "the record is consumed");
    assert_eq!(read_json(&dir.join("run.json"))["outcome"], "success");
    assert_eq!(t.done(), 1, "the last step ran once: {}", describe(&out));
    assert!(
        !dir.join("answered.json").exists(),
        "the answered-pause record is removed when the run ends"
    );
}

fn answer_file(path: &Path, text: &str) {
    fs::write(path, text).unwrap();
}

#[test]
fn two_answer_pauses_each_wait_for_their_own_file() {
    let t = Two::new();
    let a = t.h.base.join("answer-a.txt");
    let b = t.h.base.join("answer-b.txt");
    let pa = json!({"path": a}).to_string();
    let pb = json!({"path": b}).to_string();
    two_pauses(
        &t,
        ("answer", &pa),
        ("answer", &pb),
        || answer_file(&a, "yes to a"),
        // The first answer is recorded: removing its file does not make the
        // first step pause again.
        || fs::remove_file(&a).unwrap(),
        || answer_file(&b, "yes to b"),
    );
    assert_returned(&t, "first", "answer", Some("yes to a"));
    assert_returned(&t, "second", "answer", Some("yes to b"));
}

/// A resume whose start fails records no answer. The next resume records it
/// once, so it answers one pause once.
#[test]
fn an_answer_is_recorded_once_when_the_first_start_fails() {
    let t = Two::new();
    let a = t.h.base.join("answer-a.txt");
    let b = t.h.base.join("answer-b.txt");
    let pa = json!({"path": a}).to_string();
    let pb = json!({"path": b}).to_string();
    let out = t.run(("answer", &pa), ("answer", &pb));
    let dir = t.run_dir();
    assert_paused_at(&t, &dir, &out, "first", "answer");
    answer_file(&a, "yes to a");

    // A runner that answers nothing: the start fails.
    let broken = t.h.base.join("broken-runner");
    fs::write(&broken, "#!/bin/sh\nexit 1\n").unwrap();
    fs::set_permissions(&broken, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let n = attempts(&dir);
    let out = t.resume_with(&dir, &broken);
    assert_eq!(out.status.code(), Some(1), "{}", describe(&out));
    assert_eq!(attempts(&dir), n, "no attempt started: {}", describe(&out));
    assert!(dir.join("await.json").is_file(), "the run is still paused");
    assert!(!dir.join("answered.json").exists(), "nothing is recorded");

    let out = t.resume(&dir);
    assert_paused_at(&t, &dir, &out, "second", "answer");
    let answered = read_json(&dir.join("answered.json"));
    let entries = answered.as_array().unwrap();
    assert_eq!(entries.len(), 1, "{answered}");
    assert_eq!(entries[0]["value"]["result"]["text"], "yes to a");

    answer_file(&b, "yes to b");
    let out = t.resume(&dir);
    assert!(out.status.success(), "{}", describe(&out));
    assert_eq!(t.done(), 1);
}

#[test]
fn an_answer_then_a_question_each_wait_for_their_own_event() {
    let t = Two::new();
    let a = t.h.base.join("answer-a.txt");
    let pa = json!({"path": a}).to_string();
    two_pauses(
        &t,
        ("answer", &pa),
        ("question", "{}"),
        || answer_file(&a, "yes to a"),
        || fs::remove_file(&a).unwrap(),
        || {
            let o = t.h.guide("Yes to the second.");
            assert!(o.status.success(), "{}", describe(&o));
        },
    );
    assert_returned(&t, "first", "answer", Some("yes to a"));
    assert_returned(&t, "second", "question", None);
}

#[test]
fn a_question_then_an_answer_each_wait_for_their_own_event() {
    let t = Two::new();
    let b = t.h.base.join("answer-b.txt");
    let pb = json!({"path": b}).to_string();
    two_pauses(
        &t,
        ("question", "{}"),
        ("answer", &pb),
        || {
            let o = t.h.guide("Yes to the first.");
            assert!(o.status.success(), "{}", describe(&o));
        },
        || {},
        || answer_file(&b, "yes to b"),
    );
    assert_returned(&t, "first", "question", None);
    assert_returned(&t, "second", "answer", Some("yes to b"));
}
