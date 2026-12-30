//! The check `recipe await` makes before it pauses meets a spent GitHub
//! allowance: the run pauses. Any other failure of that read ends it.
//! The stand-in `gh` fails while `gh/fail` exists, with that file on
//! standard error and the status in `gh/status`. Nothing sleeps.

#![cfg(unix)]

use std::process::Output;

use serde_json::{Value, json};

use super::fixture::{PAUSED, Paused};
use crate::support::recipe_guide::{PR_URL, private_dir, show};

const FAILING_GH: &str = r#"#!/bin/sh
echo "$*" >> "$RECORD_DIR/gh/calls"
if [ -f "$RECORD_DIR/gh/first" ]; then
  mv "$RECORD_DIR/gh/first" "$RECORD_DIR/gh/first.read"
  cat "$RECORD_DIR/gh/first.read" >&2
  exit 75
fi
if [ -f "$RECORD_DIR/gh/fail" ]; then
  cat "$RECORD_DIR/gh/fail" >&2
  exit "$(cat "$RECORD_DIR/gh/status")"
fi
case "$1 $2" in
  "pr view") exec cat "$RECORD_DIR/gh/pr.json" ;;
esac
exec cat "$RECORD_DIR/gh/comments.json"
"#;

const LIMITS: &[(&str, i32)] = &[
    ("gh: API rate limit exceeded for user ID 1. (HTTP 403)\n", 1),
    (
        "GraphQL: API rate limit already exceeded for user ID 1.\n",
        1,
    ),
    (
        "gh: You have exceeded a secondary rate limit. Please wait. (HTTP 403)\n",
        1,
    ),
    ("gh: too many requests (HTTP 429)\n", 1),
    ("the allowance is spent\n", 75),
];

const ERRORS: &[&str] = &[
    "gh: No commit found for SHA: abc (HTTP 422)\n",
    "GraphQL: Could not resolve to a Repository with the name 'o/r'. (repository)\n",
    "gh: Not Found (HTTP 404)\n",
    "gh: Bad credentials (HTTP 401)\n",
    "gh: Resource not accessible by integration (HTTP 403)\n",
];

/// Each kind, its params and what its check reads. An `answer` with `after`
/// reads the comments in the check alone, one without in the mark first.
fn kinds() -> [(&'static str, String, &'static str); 4] {
    [
        (
            "check",
            json!({"repo": "o/r", "ref": "abc"}).to_string(),
            "https://github.com/o/r/commit/abc",
        ),
        (
            "pr-merge",
            json!({"repo": "o/r", "pr": 7}).to_string(),
            "https://github.com/o/r/pull/7",
        ),
        ("answer", json!({"comment_on": PR_URL}).to_string(), PR_URL),
        (
            "answer",
            json!({"comment_on": PR_URL, "after": 7}).to_string(),
            PR_URL,
        ),
    ]
}

/// The line a `question` writes when its `pr_end` cannot be read, as what
/// stands before and after the pull request and the error.
fn question_line() -> (String, String) {
    let p = fixture("question", &json!({"pr_end": PR_URL}).to_string());
    p.gh("fail", LIMITS[0].0);
    p.gh("status", "1");
    let (o, _) = await_once(&p, "run");
    assert_eq!(o.status.code(), Some(PAUSED), "{}", show(&o));
    let line = unread_line(&o);
    let (before, rest) = line.split_once(PR_URL).expect("the pull request");
    let (_, after) = rest.rsplit_once("); ").expect("the error in brackets");
    (before.to_string(), after.to_string())
}

fn unread_line(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr)
        .lines()
        .find(|l| l.contains("could not be read"))
        .unwrap_or_else(|| panic!("no line about the read: {}", show(o)))
        .to_string()
}

fn fixture(kind: &str, params: &str) -> Paused {
    let p = Paused::new(kind, params);
    crate::support::exec_stub::write_executable(&p.f.tools.join("gh"), FAILING_GH, 0o755);
    p
}

/// `recipe await` once, in a run folder of its own.
fn await_once(p: &Paused, name: &str) -> (Output, std::path::PathBuf) {
    let run = p.f.root.join(name);
    private_dir(&run);
    let c = p.f.amplihack(&[
        "recipe",
        "await",
        "--kind",
        &p.kind,
        "--params",
        &p.params,
        "--run-dir",
        run.to_str().unwrap(),
    ]);
    (p.f.run_with_stdin(c, None), run)
}

#[test]
fn a_spent_allowance_pauses_each_kind_and_writes_the_record() {
    let (before, after) = question_line();
    for (kind, params, target) in kinds() {
        let p = fixture(kind, &params);
        for (n, (stderr, status)) in LIMITS.iter().enumerate() {
            p.gh("fail", stderr);
            p.gh("status", &status.to_string());
            let (o, run) = await_once(&p, &format!("run-{n}"));
            assert_eq!(o.status.code(), Some(PAUSED), "{kind}: {}", show(&o));
            let record = p.record(&run);
            assert_eq!(record["event"]["kind"], kind);
            let err = String::from_utf8_lossy(&o.stderr);
            assert!(err.contains(stderr.trim()), "gh's words: {err}");
            let line = unread_line(&o);
            assert!(line.starts_with(&format!("{before}{target}")), "{line}");
            assert!(line.ends_with(&after), "{kind}: {line}");
        }
    }
}

#[test]
fn another_failure_ends_each_kind_without_a_record() {
    for (kind, params, _) in kinds() {
        let p = fixture(kind, &params);
        p.gh("status", "1");
        for (n, stderr) in ERRORS.iter().enumerate() {
            p.gh("fail", stderr);
            let (o, run) = await_once(&p, &format!("run-{n}"));
            assert_eq!(o.status.code(), Some(1), "{kind}: {}", show(&o));
            assert!(p.record_bytes(&run).is_none(), "{kind}: {stderr}");
        }
    }
}

/// `gh` meets the limit on the mark read and would answer otherwise if asked
/// again: a failed sign-in, no comment, or a comment that answers.
#[test]
fn a_limited_mark_read_pauses_without_another_read() {
    let comment = json!([{"id": 9, "created_at": "2999-01-01T00:00:00Z", "body": "go"}]);
    let then: [(&str, &str); 3] = [
        ("fail", ERRORS[3]),
        ("comments.json", "[]"),
        ("comments.json", &comment.to_string()),
    ];
    for (name, body) in then {
        let p = fixture("answer", &json!({"comment_on": PR_URL}).to_string());
        p.gh("first", LIMITS[4].0);
        p.gh(name, body);
        p.gh("status", "1");
        let (o, run) = await_once(&p, "run");
        assert_eq!(o.status.code(), Some(PAUSED), "{body}: {}", show(&o));
        assert_eq!(p.record(&run)["event"]["params"]["mark_missing"], true);
        assert!(unread_line(&o).contains("exit status: 75"), "{}", show(&o));
        let calls = std::fs::read_to_string(p.f.records.join("gh").join("calls")).unwrap();
        assert_eq!(calls.lines().count(), 1, "{calls}");
    }
}

/// `gh` may write any amount after the words that name the limit.
#[test]
fn a_limit_is_read_from_the_start_of_a_long_standard_error() {
    let p = fixture("pr-merge", &json!({"repo": "o/r", "pr": 7}).to_string());
    p.gh("fail", &format!("{}{}\n", LIMITS[0].0, "x".repeat(200_000)));
    p.gh("status", "1");
    let (o, run) = await_once(&p, "run");
    assert_eq!(o.status.code(), Some(PAUSED), "{:?}", o.status);
    assert!(p.record_bytes(&run).is_some());
}

/// The mark of an `answer` could not be read: the record holds the time of
/// the pause in its place.
#[test]
fn an_answer_paused_under_the_limit_counts_only_later_comments() {
    let p = fixture("answer", &json!({"comment_on": PR_URL}).to_string());
    p.gh("fail", LIMITS[0].0);
    p.gh("status", "1");
    let dir = p.run_to_pause(&[]);
    let record = p.record(&dir);
    let params: &Value = &record["event"]["params"];
    assert_eq!(params["mark_missing"], true, "{record}");
    assert_eq!(params["after"], record["paused_at"], "{record}");

    // In `recipe resume` the limit is an error and the run stays paused.
    let paused = p.record_bytes(&dir).unwrap();
    let o = p.resume(dir.file_name().unwrap().to_str().unwrap());
    assert_eq!(o.status.code(), Some(1), "{}", show(&o));
    assert_eq!(p.record_bytes(&dir).unwrap(), paused, "record unchanged");

    std::fs::remove_file(p.f.records.join("gh").join("fail")).unwrap();
    let before = json!({"id": 1, "created_at": "2000-01-01T00:00:00Z", "body": "old"});
    p.gh("comments.json", &json!([before]).to_string());
    p.resume_not_yet(&dir);
    let after = json!({"id": 2, "created_at": "2999-01-01T00:00:00Z", "body": "go on"});
    p.gh("comments.json", &json!([before, after]).to_string());
    let result = p.resume_to_end(&dir);
    assert_eq!(result["comment_id"], 2);
}
