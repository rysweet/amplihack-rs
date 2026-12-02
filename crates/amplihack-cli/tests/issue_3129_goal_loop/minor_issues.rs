//! #3564: `autodrive_minor_issues` (each by default, or one_per_pr) and the
//! judge rule field.
//!
//! Each test runs the real binary, runner, recipes and tools against the
//! stand-in gh and a stub agent whose policy imitates what rule 6 tells an
//! agent to do under `one_per_pr`: it writes the open findings to a file and
//! runs the bundle's `autodrive_followups.sh group`. The tests show that every
//! entry point carries the setting into the reading, that a resumed run keeps
//! it, and that the grouped issue is created once and then reused. They do
//! not show that a real model follows rule 6.
//!
//! Assertions read only the reading's JSON, gh calls, the stand-in's issues
//! and PATCH bodies (counting item markers) and the loop's end. Nothing reads
//! Markdown wording, and nothing sleeps.

#![cfg(target_os = "linux")]

use super::support::{Harness, describe};
use serde_json::{Value, json};

const HANDOFF: &str = r#"echo '{"action":"handoff","args":{"owner":"operator","decision":"what next","text":"One reading is enough."},"why":"Read once."}'"#;

/// Groups every open finding through the bundle's tool, then merges once
/// none is open. `END` is the action for a turn after grouping: `merge` or
/// `handoff`.
fn grouping_policy(end: &str) -> String {
    format!(
        r#"
R="$TURN/reading.json"
head=$(jq -r '.goal.pr.head' "$R")
jq -c '.goal.reviews.crusty[].minor_findings[] | select(.outcome == "open")
  | {{id, summary, evidence: "widget.txt", reason: "The fix is more than a few lines."}}' "$R" > "$STUB_LOG/open.jsonl"
restate='[.outcomes[] | {{name, status, evidence, reason}} + (if .treatment then {{treatment}} else {{}} end)]'
if [ -s "$STUB_LOG/open.jsonl" ]; then
  url=$(bash "$AMPLIHACK_HOME/amplifier-bundle/tools/autodrive_followups.sh" group --repo o/r --pr 7 \
    --findings "$STUB_LOG/open.jsonl" 2>>"$STUB_LOG/group.err")
  jq -cn --arg u "$url" --slurpfile f "$STUB_LOG/open.jsonl" \
    '{{action:"continue", args:{{}}, outcomes:[$f[] | {{name:("minor:" + .id), status:"met", treatment:"filed", evidence:$u, reason}}], why:"Grouped."}}'
elif [ "{end}" = merge ]; then
  jq -c --arg h "$head" '{{action:"merge", args:{{head:$h}}, outcomes:('"$restate"'), why:"Every finding is an item of the issue."}}' "$R"
else
  echo '{{"action":"handoff","args":{{"owner":"operator","decision":"what next","text":"Stop after grouping."}},"why":"Stop here."}}'
fi
"#
    )
}

fn goal(reading: &Value) -> &Value {
    &reading["goal"]
}

/// The distinct `finding=<id>` item markers in a body.
fn item_ids(body: &str) -> Vec<String> {
    let mut ids: Vec<String> = body
        .split("<!-- finding=")
        .skip(1)
        .map(|p| p.split(" -->").next().unwrap().to_owned())
        .collect();
    ids.dedup();
    ids
}

fn creates(h: &Harness) -> usize {
    h.calls()
        .iter()
        .filter(|c| c.starts_with("issue create"))
        .count()
}

fn patches(h: &Harness) -> Vec<Value> {
    std::fs::read_to_string(h.gh.join("patches.jsonl"))
        .unwrap_or_default()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn assert_rest_only(h: &Harness) {
    for c in h.calls() {
        assert!(!c.contains("search/"), "search call: {c}");
        assert!(!c.contains("graphql"), "GraphQL call: {c}");
    }
}

#[test]
fn one_per_pr_puts_three_findings_into_one_issue_and_the_run_merges() {
    let h = Harness::new();
    h.plant_minor_round(
        1,
        &h.initial_head,
        &[
            ("m1", "Name the file."),
            ("m2", "Fix a typo."),
            ("m3", "Join two lines."),
        ],
    );
    h.policy(&grouping_policy("merge"));
    let out = h.drive(
        "auto-drive-to-merge",
        &[
            "no_merge=false",
            "autodrive_minor_findings=file_all",
            "autodrive_minor_issues=one_per_pr",
        ],
    );
    let r = h.reading("001");
    assert_eq!(
        goal(&r)["autodrive_minor_issues"],
        json!("one_per_pr"),
        "{}",
        describe(&out)
    );
    assert_eq!(goal(&r)["autodrive_minor_issues_error"], Value::Null);
    let issues = h.issues();
    assert_eq!(issues.len(), 1, "{issues:?}\n{}", describe(&out));
    assert_eq!(creates(&h), 1);
    assert!(
        issues[0]["labels"]
            .as_array()
            .unwrap()
            .contains(&json!("follow-up"))
    );
    let body = issues[0]["body"].as_str().unwrap();
    assert_eq!(item_ids(body), vec!["m1", "m2", "m3"]);
    assert_eq!(
        body.matches("<!-- autodrive-minor-issue repo=o/r pr=7 -->")
            .count(),
        1
    );
    // Every finding reads filed, with the one issue as evidence, before the merge.
    let last = h.turns().pop().unwrap();
    let findings = goal(&h.reading(&last))["reviews"]["crusty"][0]["minor_findings"].clone();
    for f in findings.as_array().unwrap() {
        assert_eq!(f["outcome"], json!("filed"), "{f}");
        assert_eq!(
            f["evidence"],
            json!("https://github.com/o/r/issues/101"),
            "{f}"
        );
    }
    assert_eq!(h.merge_calls().len(), 1, "{:?}", h.calls());
    assert_eq!(h.loop_end()["end"], json!("merged"));
    assert_rest_only(&h);
}

#[test]
fn a_resumed_run_keeps_one_per_pr_and_reuses_the_issue_for_a_second_round() {
    let h = Harness::new();
    let ctx = [
        "no_merge=false",
        "autodrive_minor_findings=judge",
        "autodrive_minor_issues=one_per_pr",
    ];
    h.plant_minor_round(
        1,
        &h.initial_head,
        &[("m1", "Name the file."), ("m2", "Fix a typo.")],
    );
    h.policy(&grouping_policy("handoff"));
    let first = h.drive("auto-drive-to-merge", &ctx);
    assert_eq!(
        h.loop_end()["end"],
        json!("handoff"),
        "{}",
        describe(&first)
    );
    assert_eq!(creates(&h), 1);
    let before = h.turns().len();

    // The same state folder and context: a second round repeats m2 and adds m3.
    h.plant_minor_round(
        2,
        &h.initial_head,
        &[("m2", "Fix a typo."), ("m3", "Join two lines.")],
    );
    h.policy(&grouping_policy("merge"));
    let second = h.drive("auto-drive-to-merge", &ctx);
    let turns = h.turns();
    assert!(turns.len() > before, "{}", describe(&second));
    for t in &turns[before..] {
        assert_eq!(
            goal(&h.reading(t))["autodrive_minor_issues"],
            json!("one_per_pr"),
            "turn {t}"
        );
    }
    assert_eq!(creates(&h), 1, "no second issue: {:?}", h.calls());
    let p = patches(&h);
    assert_eq!(p.len(), 1, "one PATCH adds the new item: {p:?}");
    assert_eq!(p[0]["n"], json!(101));
    let body = h.issues()[0]["body"].as_str().unwrap().to_owned();
    assert_eq!(item_ids(&body), vec!["m1", "m2", "m3"]);
    assert_eq!(body.matches("<!-- finding=m2 -->").count(), 1, "{body}");
    assert_eq!(
        h.loop_end()["end"],
        json!("merged"),
        "{}",
        describe(&second)
    );
    assert_rest_only(&h);
}

/// The reading for one drive of `recipe` that hands off at once.
fn read_once(recipe: &str, extra: &[&str]) -> Value {
    let h = Harness::new();
    h.plant_minor_round(1, &h.initial_head, &[("m1", "Name the file.")]);
    h.policy(HANDOFF);
    let mut ctx = vec!["no_merge=false"];
    if recipe == "autodrive-goal-loop" {
        ctx = vec![
            "goal_tool=autodrive_pr_goal.sh",
            "goal_file=skills/auto-drive-to-merge/goal-merge-pr.md",
            "no_merge=false",
        ];
    }
    let repo = format!("repo_path={}", h.repo.display());
    if recipe == "autodrive-goal-loop" {
        ctx.push(&repo);
    }
    ctx.extend_from_slice(extra);
    let out = h.drive(recipe, &ctx);
    let turns = h.turns();
    assert!(!turns.is_empty(), "{recipe}: {}", describe(&out));
    assert_eq!(
        h.loop_end()["end"],
        json!("handoff"),
        "{recipe}: {}",
        describe(&out)
    );
    h.reading("001")
}

#[test]
fn an_unknown_value_runs_as_each_and_is_reported_from_every_entry_point() {
    for recipe in [
        "auto-drive-to-merge",
        "auto-drive-light",
        "autodrive-goal-loop",
    ] {
        let r = read_once(
            recipe,
            &[
                "autodrive_minor_findings=judge",
                "autodrive_minor_issues=ONE_PER_PR",
            ],
        );
        assert_eq!(
            goal(&r)["autodrive_minor_issues"],
            json!("each"),
            "{recipe}"
        );
        let err = goal(&r)["autodrive_minor_issues_error"]
            .as_str()
            .unwrap_or_default();
        assert!(
            !err.is_empty() && err.contains("ONE_PER_PR"),
            "{recipe}: {err}"
        );
        assert_eq!(
            goal(&r)["autodrive_minor_findings_error"],
            Value::Null,
            "{recipe}"
        );
    }
}

#[test]
fn each_an_empty_or_an_absent_value_reads_as_each() {
    for extra in [
        vec!["autodrive_minor_issues=each"],
        vec!["autodrive_minor_issues="],
        vec![],
    ] {
        let r = read_once("auto-drive-to-merge", &extra);
        assert_eq!(
            goal(&r)["autodrive_minor_issues"],
            json!("each"),
            "{extra:?}"
        );
        assert_eq!(
            goal(&r)["autodrive_minor_issues_error"],
            Value::Null,
            "{extra:?}"
        );
    }
}

#[test]
fn the_judge_rule_field_is_set_only_under_judge() {
    for (value, set) in [
        ("judge", true),
        ("fix_all", false),
        ("file_all", false),
        ("bogus", false),
    ] {
        let arg = format!("autodrive_minor_findings={value}");
        let r = read_once("auto-drive-light", &[arg.as_str()]);
        let rule = &goal(&r)["autodrive_minor_judge_rule"];
        if set {
            assert!(
                rule.as_str().is_some_and(|s| !s.is_empty()),
                "{value}: {rule}"
            );
        } else {
            assert_eq!(rule, &Value::Null, "{value}");
        }
    }
}
