//! Pause, then resume, on each built-in event kind and on a source added in
//! configuration alone. Each test first resumes before the event, which
//! leaves the record as it was and starts nothing, then makes the event
//! happen by writing a file and resumes the same run to its end.

use std::path::Path;

use serde_json::{Value, json};

use super::fixture::Paused;
use crate::support::recipe_guide::{PR_URL, private_file, show};

fn paused(kind: &str, params: Value) -> Paused {
    Paused::new(kind, &params.to_string())
}

#[test]
fn answer_file_pauses_then_resumes_the_same_run() {
    let p = Paused::new("answer", "{}");
    let path = p.f.root.join("answer.txt");
    let p = Paused {
        params: json!({"path": path}).to_string(),
        ..p
    };
    let dir = p.run_to_pause(&[]);
    p.resume_not_yet(&dir);
    private_file(&path, "yes, go on");
    let result = p.resume_to_end(&dir);
    assert_eq!(result["text"], "yes, go on");
}

#[test]
fn answer_comment_pauses_then_resumes_on_a_newer_comment() {
    let p = paused("answer", json!({"comment_on": PR_URL, "after": 100}));
    p.gh(
        "comments.json",
        r#"[{"id":100,"body":"old","user":{"login":"a"}}]"#,
    );
    let dir = p.run_to_pause(&[]);
    p.resume_not_yet(&dir);
    p.gh(
        "comments.json",
        r#"[{"id":100,"body":"old","user":{"login":"a"}},{"id":101,"body":"merge it","user":{"login":"b"}}]"#,
    );
    let result = p.resume_to_end(&dir);
    assert_eq!(result["comment_id"], 101);
    assert_eq!(result["text"], "merge it");
}

#[test]
fn an_unmarked_comment_answer_ignores_existing_comments_and_other_authors() {
    // No `after`: the pull request already holds the run's own comment and
    // a bot's, and neither may answer. The pause marks the newest comment.
    let p = paused(
        "answer",
        json!({"comment_on": PR_URL, "author": "maintainer"}),
    );
    p.gh(
        "comments.json",
        r#"[{"id":7,"body":"status","user":{"login":"maintainer"}},{"id":9,"body":"ci","user":{"login":"ci[bot]"}}]"#,
    );
    let dir = p.run_to_pause(&[]);
    assert_eq!(p.record(&dir)["event"]["params"]["after"], 9);
    // A newer comment by another author does not answer it.
    p.gh(
        "comments.json",
        r#"[{"id":7,"body":"status","user":{"login":"maintainer"}},{"id":9,"body":"ci","user":{"login":"ci[bot]"}},{"id":10,"body":"done","user":{"login":"ci[bot]"}}]"#,
    );
    p.resume_not_yet(&dir);
    p.gh(
        "comments.json",
        r#"[{"id":7,"body":"status","user":{"login":"maintainer"}},{"id":10,"body":"done","user":{"login":"ci[bot]"}},{"id":11,"body":"go","user":{"login":"Maintainer"}}]"#,
    );
    let result = p.resume_to_end(&dir);
    assert_eq!(result["comment_id"], 11);
    assert_eq!(result["text"], "go");
}

#[test]
fn a_malformed_after_fails_at_once_and_does_not_pause() {
    let p = paused(
        "answer",
        json!({"comment_on": PR_URL, "after": "last tuesday"}),
    );
    let o = p.run(&[]);
    assert_ne!(
        o.status.code(),
        Some(super::fixture::PAUSED),
        "{}",
        show(&o)
    );
    assert_eq!(p.f.record("await.rc.1").trim(), "1", "{}", show(&o));
    assert!(p.record_bytes(&p.run_dir(1)).is_none());
}

#[test]
fn pr_merge_pauses_then_resumes_when_the_other_pr_merges() {
    let p = paused("pr-merge", json!({"repo": "o/r", "pr": 8}));
    p.gh("pr.json", r#"{"state":"OPEN"}"#);
    let dir = p.run_to_pause(&[]);
    p.resume_not_yet(&dir);
    p.gh("pr.json", r#"{"state":"MERGED"}"#);
    let result = p.resume_to_end(&dir);
    assert_eq!(result["outcome"], "merged");
    assert_eq!(result["pr"], 8);
}

#[test]
fn pr_merge_counts_a_close_as_resolved() {
    let p = paused("pr-merge", json!({"repo": "o/r", "pr": 8}));
    p.gh("pr.json", r#"{"state":"OPEN"}"#);
    let dir = p.run_to_pause(&[]);
    p.gh("pr.json", r#"{"state":"CLOSED"}"#);
    assert_eq!(p.resume_to_end(&dir)["outcome"], "closed");
}

#[test]
fn check_pauses_then_resumes_when_the_check_concludes() {
    let p = paused(
        "check",
        json!({"repo": "o/r", "ref": "abc123", "name": "ci"}),
    );
    p.gh(
        "check-runs.json",
        r#"{"check_runs":[{"name":"ci","status":"in_progress","conclusion":null},{"name":"lint","status":"completed","conclusion":"success"}]}"#,
    );
    let dir = p.run_to_pause(&[]);
    p.resume_not_yet(&dir);
    p.gh(
        "check-runs.json",
        r#"{"check_runs":[{"name":"ci","status":"completed","conclusion":"failure"}]}"#,
    );
    let result = p.resume_to_end(&dir);
    assert_eq!(result["checks"][0]["conclusion"], "failure");
}

#[test]
fn question_pauses_then_resumes_on_new_guidance() {
    let p = paused("question", json!({}));
    let dir = p.run_to_pause(&[]);
    let rec = p.record(&dir);
    assert_eq!(rec["owner"], "the operator");
    assert_eq!(rec["question"], "Go on?");
    p.resume_not_yet(&dir);
    let run_id = dir.file_name().unwrap().to_str().unwrap();
    let o = p.f.guide_text(&[run_id], "Yes, go on.");
    assert!(o.status.success(), "{}", show(&o));
    let result = p.resume_to_end(&dir);
    assert_eq!(result["kind"], "question");
    assert!(result["entry"].as_str().unwrap().ends_with(".md"));
}

/// A source named only in the user config file. Its command gets the
/// params on stdin and says "not yet" (exit 1) until a file exists.
#[test]
fn a_source_registered_only_in_config_pauses_and_resumes() {
    let p = paused("chat", json!({"channel": "ops"}));
    let source = p.f.tools.join("chat-source");
    crate::support::exec_stub::write_executable(
        &source,
        r#"#!/bin/sh
cat > "$RECORD_DIR/chat.stdin"
[ -f "$RECORD_DIR/chat.answer" ] || exit 1
printf '{"reply":"%s"}\n' "$(cat "$RECORD_DIR/chat.answer")"
"#,
        0o755,
    );
    private_file(
        &p.f.home.join(".amplihack").join("config.toml"),
        format!(
            "[await.sources.chat]\ncommand = [{:?}]\n",
            source.display().to_string()
        ),
    );
    let dir = p.run_to_pause(&[]);
    let stdin: Value = serde_json::from_str(&p.f.record("chat.stdin")).unwrap();
    assert_eq!(stdin["channel"], "ops");
    p.resume_not_yet(&dir);
    private_file(&p.f.records.join("chat.answer"), "ship it");
    assert_eq!(p.resume_to_end(&dir)["reply"], "ship it");
}

/// The saved inputs of the first attempt reach the resumed attempt.
#[test]
fn resume_hands_back_the_recorded_context() {
    let p = Paused::new("answer", "{}");
    let path = p.f.root.join("answer.txt");
    let p = Paused {
        params: json!({"path": path}).to_string(),
        ..p
    };
    let dir = p.run_to_pause(&["-c", "task_description=carry me"]);
    assert!(dir.join("await-context.json").is_file());
    private_file(&path, "ok");
    p.resume_to_end(&dir);
    assert!(p.f.record("context.2").contains("carry me"));
}

fn is_under(path: &Path, dir: &Path) -> bool {
    path.starts_with(dir)
}

#[test]
fn an_unknown_source_fails_at_once_and_does_not_pause() {
    let p = paused("nosuch", json!({}));
    let o = p.run(&[]);
    assert_ne!(
        o.status.code(),
        Some(super::fixture::PAUSED),
        "{}",
        show(&o)
    );
    assert!(!o.status.success());
    let dir = p.run_dir(1);
    assert!(is_under(&dir, &p.f.runs()));
    assert!(p.record_bytes(&dir).is_none());
}

/// A drive's question names its pull request in `pr_end`. When `gh` cannot
/// read the pull request at pause time, that is "not yet": the run still
/// writes its record and exits 86. In `recipe resume` the same failure is an
/// error, and the run stays paused with nothing started.
#[test]
fn a_question_pause_whose_gh_fails_still_writes_its_record() {
    // No gh/pr.json: the stand-in gh fails on `pr view`.
    let p = paused("question", json!({"pr_end": PR_URL}));
    let dir = p.run_to_pause(&[]);
    assert!(p.f.record("gh.calls").contains("pr view"), "gh was asked");
    assert_eq!(p.record(&dir)["event"]["params"]["pr_end"], PR_URL);

    let before = p.record_bytes(&dir).unwrap();
    let o = p.resume(dir.file_name().unwrap().to_str().unwrap());
    assert_eq!(o.status.code(), Some(1), "{}", show(&o));
    assert_eq!(p.record_bytes(&dir).unwrap(), before, "record unchanged");
    assert_eq!(p.attempts(), 1, "nothing started");
}

/// An answer that comes for a pull request its owner has already closed
/// says so: the result carries `pr_end`, so the resumed drive reads the
/// close at entry and ends closed instead of building again.
#[test]
fn an_answer_for_a_closed_pull_request_carries_its_end() {
    let p = paused("question", json!({"pr_end": PR_URL}));
    p.gh("pr.json", r#"{"state":"OPEN"}"#);
    let dir = p.run_to_pause(&[]);
    p.gh("pr.json", r#"{"state":"CLOSED"}"#);
    let run_id = dir.file_name().unwrap().to_str().unwrap();
    let o = p.f.guide_text(&[run_id], "Leave it.");
    assert!(o.status.success(), "{}", show(&o));
    let result = p.resume_to_end(&dir);
    assert!(result["entry"].as_str().unwrap().ends_with(".md"));
    assert_eq!(result["pr_end"], "closed", "{result}");
    assert_eq!(result["pr"], PR_URL, "{result}");
}

/// An answer does not hide a pull request state `gh` cannot read: the
/// resume is refused and starts nothing, since a drive whose pull request
/// was closed would otherwise build again. Once `gh` reads it, the same
/// answer wakes the run.
#[test]
fn an_answer_with_an_unreadable_pull_request_starts_nothing() {
    let p = paused("question", json!({"pr_end": PR_URL}));
    let dir = p.run_to_pause(&[]);
    let run_id = dir.file_name().unwrap().to_str().unwrap();
    let o = p.f.guide_text(&[run_id], "Leave it.");
    assert!(o.status.success(), "{}", show(&o));
    let before = p.record_bytes(&dir).unwrap();
    let o = p.resume(run_id);
    assert_eq!(o.status.code(), Some(1), "{}", show(&o));
    assert_eq!(p.record_bytes(&dir).unwrap(), before, "record unchanged");
    assert_eq!(p.attempts(), 1, "nothing started");

    p.gh("pr.json", r#"{"state":"OPEN"}"#);
    assert!(p.resume_to_end(&dir)["entry"].is_string());
}
