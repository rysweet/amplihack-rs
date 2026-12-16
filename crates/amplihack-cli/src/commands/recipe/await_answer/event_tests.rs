use super::*;
use crate::commands::recipe::await_answer::answer::{answer_file, comment_by, comment_is_after};
use crate::commands::recipe::await_answer::{answer::answer_mark_now, question::guidance_mark_now};
use crate::run_guidance::GUIDANCE_DIR;

#[test]
fn comment_marks_compare_by_id_or_time() {
    let c = json!({"id": 10, "created_at": "2026-12-15T10:00:00Z"});
    assert!(comment_is_after(&c, &json!(9)));
    assert!(!comment_is_after(&c, &json!(10)));
    assert!(comment_is_after(&c, &json!("9")));
    assert!(comment_is_after(&c, &json!("2026-12-15T09:59:59Z")));
    assert!(!comment_is_after(&c, &json!("2026-12-15T10:00:00Z")));
    assert!(comment_is_after(&c, &Value::Null));
}

#[test]
fn after_is_a_comment_id_or_an_rfc3339_time() {
    for good in [
        json!(0),
        json!(12),
        json!("12"),
        json!("2026-12-15T10:00:00Z"),
    ] {
        assert!(validate_after(Some(&good)).is_ok(), "{good}");
    }
    assert!(validate_after(None).is_ok());
    for bad in [
        json!("yesterday"),
        json!(""),
        json!(-1),
        json!(1.5),
        json!(true),
        json!({}),
        json!("99999999999999999999999"),
    ] {
        assert!(validate_after(Some(&bad)).is_err(), "{bad}");
    }
}

#[test]
fn an_author_filter_matches_the_login_only() {
    let c = json!({"id": 3, "user": {"login": "Maintainer"}});
    assert!(comment_by(&c, None));
    assert!(comment_by(&c, Some("maintainer")));
    assert!(!comment_by(&c, Some("github-actions[bot]")));
    assert!(!comment_by(&json!({"id": 4}), Some("maintainer")));
    assert!(validate_author(Some(&json!("github-actions[bot]"))).is_ok());
    assert!(validate_author(Some(&json!("a b"))).is_err());
    assert!(validate_author(Some(&json!(""))).is_err());
}

#[test]
fn a_path_answer_keeps_its_params_unmarked() {
    let params = json!({"path": "/tmp/answer"});
    assert_eq!(answer_mark_now("answer", &params).unwrap(), params);
    let marked = json!({"comment_on": "https://github.com/o/r/pull/1", "after": 7});
    assert_eq!(answer_mark_now("answer", &marked).unwrap(), marked);
    assert_eq!(answer_mark_now("question", &json!({})).unwrap(), json!({}));
}

#[test]
fn refs_and_repos_that_could_be_options_are_refused() {
    for r in ["-x", "../a", "/a", "a b", "", "a..b"] {
        assert!(git_ref(&json!({"ref": r})).is_err(), "{r:?}");
    }
    assert!(git_ref(&json!({"ref": "feat/x-1"})).is_ok());
    assert!(repo_of(&json!({"repo": "-o/r"})).is_err());
    assert!(repo_and_number(&json!({"repo": "o/r", "pr": "0"})).is_err());
    assert_eq!(
        repo_and_number(&json!({"repo": "o/r", "pr": 7})).unwrap().1,
        7
    );
}

#[test]
fn kind_names_are_lowercase_words() {
    assert!(valid_kind_name("pr-merge"));
    assert!(valid_kind_name("chat_ops2"));
    for bad in ["", "Chat", "1x", "a b", "a/b", &"x".repeat(65)] {
        assert!(!valid_kind_name(bad), "{bad:?}");
    }
}

#[test]
fn a_question_is_answered_by_an_entry_after_the_mark() {
    let tmp = tempfile::tempdir().unwrap();
    let run = tmp.path().canonicalize().unwrap();
    let dir = run.join(GUIDANCE_DIR);
    std::fs::create_dir(&dir).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    let old = "20261215T100000.000000000Z-1-0.md";
    std::fs::write(dir.join(old), "x").unwrap();
    let mark = guidance_mark_now(&json!({}), &run);
    assert_eq!(mark, old);
    let ctx = CheckCtx {
        run_dir: &run,
        guidance_mark: &mark,
        pausing: false,
    };
    assert_eq!(
        check_once("question", &json!({}), &ctx).unwrap(),
        Outcome::NotYet
    );
    let new = "20261215T100001.000000000Z-1-0.md";
    std::fs::write(dir.join(new), "y").unwrap();
    match check_once("question", &json!({}), &ctx).unwrap() {
        Outcome::Occurred(v) => assert_eq!(v["entry"], new),
        other => panic!("{other:?}"),
    }
}

#[test]
fn an_answer_file_must_be_a_regular_file_and_not_a_symlink() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("answer.txt");
    assert_eq!(answer_file(&path).unwrap(), Outcome::NotYet);
    std::fs::write(tmp.path().join("real"), "yes").unwrap();
    std::os::unix::fs::symlink(tmp.path().join("real"), &path).unwrap();
    assert!(answer_file(&path).is_err());
    std::fs::remove_file(&path).unwrap();
    std::fs::write(&path, "go ahead").unwrap();
    match answer_file(&path).unwrap() {
        Outcome::Occurred(v) => assert_eq!(v["text"], "go ahead"),
        other => panic!("{other:?}"),
    }
    assert!(answer_file(Path::new("relative")).is_err());
}
