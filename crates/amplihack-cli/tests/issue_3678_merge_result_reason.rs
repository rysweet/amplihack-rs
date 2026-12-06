//! #3678: the goal loop receives the merge step's public-text refusal.
//!
//! Contract: docs/reference/autodrive-goal-loop.md, "Private terms in the
//! merge text".
//!
//! `autodrive_pr_goal.sh act merge` runs the merge step with
//! `AMPLIHACK_PUBLIC_TEXT_DENY_FILE` set. A term in the PR description stops
//! the merge, and the step's result and reason reach `merge-result.json` and
//! the turn's `result.json`. The reason names no term and no path. Missing,
//! the deny file stops the merge with `refused`, and no path is recorded.
//!
//! A child of issue_2575_agentic_merge_ready.rs: it uses that module's fakes
//! (`FAKE_GH`, `FAKE_AMPLIHACK`) and fixtures (`Fx`, the merge action). The
//! term is a made-up word. No wording is asserted.

use super::*;

const TERM: &str = "zorblaxhost";

fn deny_file(fx: &Fx, name: &str) -> String {
    let path = fx.root.join(name);
    std::fs::write(&path, format!("unrelatedterm\n{TERM}\n")).unwrap();
    path.display().to_string()
}

/// True when `text` holds `word` as a whole word, ASCII case ignored.
fn has_word(text: &str, word: &str) -> bool {
    text.to_ascii_lowercase()
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .any(|w| w == word)
}

#[test]
fn a_private_term_reaches_the_loop_as_message_unavailable_in_merge_result() {
    let Some((fx, head)) = merge_action_fixture() else {
        return;
    };
    let deny = deny_file(&fx, "deny-terms");
    fx.set(
        "body",
        &format!("Description text for {TERM}.\n\n## Merge readiness\nVerdict: MERGE_READY\n"),
    );
    let turn = merge_at(&fx, &head, &[("AMPLIHACK_PUBLIC_TEXT_DENY_FILE", &deny)]);
    assert_eq!(turn.out.status.code(), Some(0), "{}", show(&turn.out));
    assert_no_merge_attempt(&fx);

    let v = merge_record(&fx);
    assert_eq!(v["result"], json!("message-unavailable"), "{v}");
    assert_eq!(v["expected_head"], json!(head));
    assert_eq!(v["run_id"], json!(RUN_ID));
    assert_eq!(v["handoff"], json!("false"));
    let reason = v["reason"].as_str().unwrap_or_default();
    assert!(!reason.is_empty(), "the loop receives a reason: {v}");

    let r = turn.result();
    assert_eq!(r["outcome"], json!("message-unavailable"), "{r}");
    assert_eq!(
        r["summary"],
        json!(reason),
        "the turn carries the same reason"
    );

    let record = std::fs::read_to_string(fx.state.join("merge-result.json")).unwrap();
    for text in [record.as_str(), &r.to_string(), &show(&turn.out)] {
        assert!(!has_word(text, TERM), "a term was recorded: {text}");
        assert!(
            !text.contains(&deny),
            "the deny file's path was recorded: {text}"
        );
    }
}

#[test]
fn an_unreadable_deny_file_reaches_the_loop_as_refused_without_its_path() {
    let Some((fx, head)) = merge_action_fixture() else {
        return;
    };
    let missing = fx.root.join("no-such-deny-file").display().to_string();
    let turn = merge_at(&fx, &head, &[("AMPLIHACK_PUBLIC_TEXT_DENY_FILE", &missing)]);
    assert_eq!(turn.out.status.code(), Some(0), "{}", show(&turn.out));
    assert_no_merge_attempt(&fx);

    let v = merge_record(&fx);
    assert_eq!(v["result"], json!("refused"), "{v}");
    let reason = v["reason"].as_str().unwrap_or_default();
    assert!(
        reason.contains("AMPLIHACK_PUBLIC_TEXT_DENY_FILE"),
        "the reason names the variable: {v}"
    );
    let record = std::fs::read_to_string(fx.state.join("merge-result.json")).unwrap();
    for text in [
        record.as_str(),
        &turn.result().to_string(),
        &show(&turn.out),
    ] {
        assert!(
            !text.contains("no-such-deny-file"),
            "the path was recorded: {text}"
        );
    }
}

#[test]
fn an_unset_deny_file_leaves_the_merge_action_unchanged() {
    let Some((fx, head)) = merge_action_fixture() else {
        return;
    };
    fx.set(
        "body",
        &format!("Description text for {TERM}.\n\n## Merge readiness\nVerdict: MERGE_READY\n"),
    );
    let turn = merge_at(&fx, &head, &[]);
    assert_eq!(turn.out.status.code(), Some(0), "{}", show(&turn.out));
    assert_eq!(turn.outcome(), json!("merged"), "{}", turn.result());
    assert_eq!(merge_record(&fx)["result"], json!("merged"));
}
