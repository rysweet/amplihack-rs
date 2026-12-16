use super::*;
use serde_json::json;

fn saved() -> Map<String, Value> {
    serde_json::from_value(json!({
        "task_description": "do the thing",
        "no_merge": "false",
        "autodrive_authorization": "{}",
        "autodrive_goal_pr": "7",
        "autodrive_dry_run": "true",
        "autodrive_minor_findings": "judge",
        "autodrive_minor_issues": "one_per_pr",
        "AMPLIHACK_HOME": "/x",
        "should_publish": "true",
        "await_result": "stale",
    }))
    .unwrap()
}

fn pr() -> PrRef {
    PrRef {
        owner: "o".to_string(),
        repo: "r".to_string(),
        number: 41,
    }
}

fn context(
    saved: &Map<String, Value>,
    state_dir: &str,
    drive: bool,
    pr: Option<&PrRef>,
) -> Vec<String> {
    resume_context(&ResumeInputs {
        saved,
        autodrive_state_dir: state_dir,
        result: &json!({"ok": true}),
        drive,
        pr,
    })
}

#[test]
fn a_resumed_drive_never_carries_merge_authority() {
    let args = context(&saved(), "/state", true, None);
    for kept in [
        "task_description=do the thing",
        "no_merge=true",
        "autodrive_dry_run=true",
        "autodrive_state_dir=/state",
        r#"await_result={"ok":true}"#,
    ] {
        assert!(args.contains(&kept.to_string()), "{kept} missing: {args:?}");
    }
    for refused in [
        "no_merge=false",
        "autodrive_authorization={}",
        "autodrive_goal_pr=7",
        "AMPLIHACK_HOME=/x",
        "should_publish=true",
        "await_result=stale",
    ] {
        assert!(!args.contains(&refused.to_string()), "{refused} kept");
    }
}

/// Finding 9: operator settings with the `autodrive_` prefix survive.
#[test]
fn operator_drive_settings_are_kept() {
    let args = context(&saved(), "", true, None);
    assert!(args.contains(&"autodrive_minor_findings=judge".to_string()));
    assert!(args.contains(&"autodrive_minor_issues=one_per_pr".to_string()));
}

/// Finding 9: a dead run (no record state folder) keeps the operator's.
#[test]
fn a_dead_drive_keeps_the_operators_state_folder() {
    let mut saved = saved();
    saved.insert("autodrive_state_dir".into(), json!("/operator/state"));
    let args = context(&saved, "", true, None);
    assert!(args.contains(&"autodrive_state_dir=/operator/state".to_string()));
    let args = context(&saved, "/record/state", true, None);
    assert!(args.contains(&"autodrive_state_dir=/record/state".to_string()));
    assert_eq!(
        args.iter()
            .filter(|a| a.starts_with("autodrive_state_dir="))
            .count(),
        1
    );
}

/// Finding 10: a stored truthy `no_merge` is kept for any recipe; a value
/// that would turn merging on is dropped.
#[test]
fn another_recipe_keeps_merging_off_but_never_turns_it_on() {
    let args = context(&saved(), "", false, None);
    assert!(args.contains(&"task_description=do the thing".to_string()));
    assert!(!args.iter().any(|a| a.starts_with("no_merge=")));
    let mut off = saved();
    off.insert("no_merge".into(), json!("true"));
    let args = context(&off, "", false, None);
    assert!(args.contains(&"no_merge=true".to_string()));
    off.insert("no_merge".into(), json!(true));
    let args = context(&off, "", false, None);
    assert!(args.contains(&"no_merge=true".to_string()));
}

/// Finding 1: a task-started drive is given its pull request back.
#[test]
fn a_task_started_drive_gets_its_pull_request() {
    let args = context(&saved(), "", true, Some(&pr()));
    assert!(args.contains(&"pr_number=41".to_string()));
    assert!(args.contains(&"pr_url=https://github.com/o/r/pull/41".to_string()));
    // One the operator named is never replaced.
    let mut named = saved();
    named.insert("pr_number".into(), json!(12));
    let args = context(&named, "", true, Some(&pr()));
    assert!(args.contains(&"pr_number=12".to_string()));
    assert!(
        !args
            .iter()
            .any(|a| a == "pr_number=41" || a.starts_with("pr_url="))
    );
    // Another recipe is not given one.
    let args = context(&saved(), "", false, Some(&pr()));
    assert!(
        !args
            .iter()
            .any(|a| a.starts_with("pr_number=") || a.starts_with("pr_url="))
    );
}
