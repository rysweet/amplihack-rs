//! Issue #3427: a build that delivered nothing does not end as a success.
//!
//! The build goal loop's report (`autodrive_build_run.sh report`, the
//! `workflow_result` output of default-workflow's `build-report` step)
//! records whether the build delivered: `delivered` is `true` when an open,
//! draft or merged pull request was found, or a closed one this run recorded
//! itself or the loop ended `closed` on, or when the run's settings allow a
//! no-op and the worktree holds no change; `false` when neither holds,
//! including when the pull request lookup failed or the repository is unknown
//! and the loop recorded no pull request of its own; `null` only when a pull
//! request was found by branch or context and its state could not be read.
//! With `false` or `null`, the report also records the last turn and the work
//! left in the worktree (`undelivered`).
//!
//! This module reads that record, never the summary's words. When the final
//! context holds a build report whose `delivered` is `false`, the run's
//! result is not a success, and the reason and the undelivered work go into
//! the end record (`run.json`) and the log pointer. When `delivered` is
//! `null`, the result is left as it was, but the record, with its reason and
//! what the worktree holds, goes into the same places, and the log pointer's
//! `delivery` field reads `unconfirmed` ([`pointer_delivery`]), so a reader
//! tells the cases apart from fields, never from the reason's words. `true`, any other value, and a run with no build report leave the
//! result and the end record exactly as they were. Nothing here stops or
//! changes the work. A result that failed only on this rule is
//! not classified or retried; one whose runner also failed is classified and
//! retried as before ([`failed_only_on_delivery`]).
//!
//! docs/reference/build-goal-loop.md#a-build-that-delivered-nothing

use super::super::RecipeRunResult;
use serde_json::{Map as JsonMap, Value as JsonValue, json};

/// The key in [`RecipeRunResult::extra`] that holds the record of an
/// undelivered build, or of one whose delivery could not be confirmed:
/// `{delivered, reason, end, last_turn, branch, worktree, base,
/// unpushed_commits, staged, unstaged, untracked, errors, runner_succeeded}`.
/// `delivered` is `false` for a build that delivered nothing and `null` for
/// one whose delivery could not be confirmed; only `false` changes the result.
/// `runner_succeeded` is the runner's own verdict before this rule applied:
/// `false` means a step of the run failed as well, and that failure is
/// classified and retried as any other.
pub(crate) const BUILD_DELIVERY_KEY: &str = "build_delivery";

/// The context key that holds the build report.
const WORKFLOW_RESULT_KEY: &str = "workflow_result";

/// The build report in `context`, when there is one that is a JSON object.
fn build_report(context: &JsonMap<String, JsonValue>) -> Option<JsonValue> {
    let report = match context.get(WORKFLOW_RESULT_KEY)? {
        JsonValue::String(text) => serde_json::from_str::<JsonValue>(text.trim()).ok()?,
        JsonValue::Object(map) => JsonValue::Object(map.clone()),
        _ => return None,
    };
    report.is_object().then_some(report)
}

/// The record of a build that delivered nothing, read from the build report
/// in `context`, or `None` when the context holds no report, or one whose
/// `delivered` is anything but `false`.
pub(crate) fn undelivered_build(context: &JsonMap<String, JsonValue>) -> Option<JsonValue> {
    let report = build_report(context)?;
    if report.get("delivered") != Some(&JsonValue::Bool(false)) {
        return None;
    }
    Some(record_from(&report))
}

/// The record of a build whose delivery could not be confirmed: the report
/// holds `delivered` with the value `null` (a pull request was found by
/// branch or context and its state could not be read). `None` when the field is absent or has any other
/// value, so a run with no build report is never annotated.
pub(crate) fn unconfirmed_delivery(context: &JsonMap<String, JsonValue>) -> Option<JsonValue> {
    let report = build_report(context)?;
    if report.get("delivered") != Some(&JsonValue::Null) {
        return None;
    }
    Some(record_from(&report))
}

fn record_from(report: &JsonValue) -> JsonValue {
    let undelivered = report
        .get("undelivered")
        .and_then(JsonValue::as_object)
        .cloned()
        .unwrap_or_default();
    let field = |name: &str| undelivered.get(name).cloned().unwrap_or(JsonValue::Null);
    let list = |name: &str| match undelivered.get(name) {
        Some(JsonValue::Array(items)) => JsonValue::Array(items.clone()),
        _ => JsonValue::Array(Vec::new()),
    };
    let errors = match report.get("errors") {
        Some(JsonValue::Array(items)) => JsonValue::Array(items.clone()),
        _ => JsonValue::Array(Vec::new()),
    };
    let mut record = json!({
        "delivered": report.get("delivered").cloned().unwrap_or(JsonValue::Null),
        "end": report.get("end").cloned().unwrap_or(JsonValue::Null),
        "last_turn": report.get("last_turn").cloned().unwrap_or(JsonValue::Null),
        "branch": field("branch"),
        "worktree": field("worktree"),
        "base": field("base"),
        "unpushed_commits": list("unpushed_commits"),
        "staged": list("staged"),
        "unstaged": list("unstaged"),
        "untracked": list("untracked"),
        "errors": errors,
    });
    let reason = reason_from(&record);
    record["reason"] = JsonValue::String(reason);
    record
}

/// Applies the rule to a parsed run result: when its context holds a build
/// report that says the build delivered nothing, the result is not a
/// success and [`BUILD_DELIVERY_KEY`] records why. Returns the reason, or
/// `None` when the result is left as it was.
pub(crate) fn apply_build_delivery(result: &mut RecipeRunResult) -> Option<String> {
    let Some(record) = undelivered_build(&result.context) else {
        return note_unconfirmed_delivery(result);
    };
    let reason = record
        .get("reason")
        .and_then(JsonValue::as_str)
        .unwrap_or_default()
        .to_string();
    eprintln!(
        "ERROR: the build delivered no pull request; the run ends as failed: {reason} [#3427]"
    );
    let mut record = record;
    record["runner_succeeded"] = JsonValue::Bool(result.success);
    result.success = false;
    result.extra.insert(BUILD_DELIVERY_KEY.to_string(), record);
    Some(reason)
}

/// A build report whose `delivered` is `null`: the result keeps its success
/// or failure, and the record (with its reason) goes into
/// [`BUILD_DELIVERY_KEY`] so the end record and the log pointer show that
/// delivery was not confirmed. Returns the reason, or `None` when the report
/// does not say `null`.
fn note_unconfirmed_delivery(result: &mut RecipeRunResult) -> Option<String> {
    let mut record = unconfirmed_delivery(&result.context)?;
    let reason = record
        .get("reason")
        .and_then(JsonValue::as_str)
        .unwrap_or_default()
        .to_string();
    eprintln!(
        "WARNING: the build's delivery could not be confirmed; the run's outcome is unchanged: {reason} [#3427]"
    );
    record["runner_succeeded"] = JsonValue::Bool(result.success);
    result.extra.insert(BUILD_DELIVERY_KEY.to_string(), record);
    Some(reason)
}

/// Whether a result failed only because its build delivered nothing: the
/// rule applied and the runner itself reported success. Such a result is a
/// reported outcome, not a fault, so it is not classified or retried. A
/// result whose runner also failed is not, and its failure is classified as
/// any other.
pub(crate) fn failed_only_on_delivery(result: &RecipeRunResult) -> bool {
    let Some(record) = result.extra.get(BUILD_DELIVERY_KEY) else {
        return false;
    };
    record.get("delivered") == Some(&JsonValue::Bool(false))
        && record
            .get("runner_succeeded")
            .and_then(JsonValue::as_bool)
            .unwrap_or(false)
}

/// The reason and the undelivered work recorded in a result, for the end
/// record.
pub(crate) fn recorded(result: &RecipeRunResult) -> Option<(String, JsonValue)> {
    let record = result.extra.get(BUILD_DELIVERY_KEY)?;
    let reason = record.get("reason")?.as_str()?.to_string();
    Some((reason, record.clone()))
}

/// The log pointer's `delivery` field for a result: `undelivered` when the
/// build report said `delivered` `false`, `unconfirmed` when it said `null`,
/// and `None` otherwise.
pub(crate) fn pointer_delivery(result: &RecipeRunResult) -> Option<&'static str> {
    match result.extra.get(BUILD_DELIVERY_KEY)?.get("delivered")? {
        JsonValue::Bool(false) => Some("undelivered"),
        JsonValue::Null => Some("unconfirmed"),
        _ => None,
    }
}

/// One line built from the record's fields: how the loop ended, the last
/// turn's class and detail, the branch and the counts of what is left.
fn reason_from(record: &JsonValue) -> String {
    let text = |value: &JsonValue| value.as_str().map(str::to_string);
    let count = |name: &str| record[name].as_array().map_or(0, Vec::len);
    let end = text(&record["end"]).unwrap_or_else(|| "without an end record".to_string());
    let mut parts = if record["delivered"].is_null() {
        vec![format!(
            "delivery could not be confirmed: the build loop ended {end} and the state of the pull request found could not be read; the run's outcome is unchanged"
        )]
    } else {
        vec![format!("the build loop ended {end} with no pull request")]
    };
    if let Some(errors) = record["errors"].as_array()
        && !errors.is_empty()
    {
        let errors: Vec<&str> = errors.iter().filter_map(JsonValue::as_str).collect();
        parts.push(format!("errors: {}", errors.join(" | ")));
    }
    let turn = &record["last_turn"];
    if turn.is_object() {
        let mut line = format!(
            "last turn {} {}",
            turn["number"],
            text(&turn["outcome"]).unwrap_or_else(|| "unknown".to_string())
        );
        if let Some(class) = text(&turn["class"]) {
            line.push_str(&format!(" class={class}"));
            if let Some(retryable) = turn["retryable"].as_bool() {
                line.push_str(&format!(" retryable={retryable}"));
            }
        }
        if let Some(detail) = text(&turn["detail"]) {
            line.push_str(&format!(" detail={detail}"));
        }
        parts.push(line);
    }
    if let Some(branch) = text(&record["branch"]) {
        parts.push(format!("branch {branch}"));
    }
    parts.push(format!(
        "{} unpushed commits, {} staged, {} unstaged and {} untracked files left in the worktree",
        count("unpushed_commits"),
        count("staged"),
        count("unstaged"),
        count("untracked")
    ));
    let line = parts.join("; ");
    // The pointer bounds each value; keep the reason well inside it.
    match line.char_indices().nth(900) {
        Some((cut, _)) => format!("{}...", &line[..cut]),
        None => line,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn context(report: JsonValue) -> JsonMap<String, JsonValue> {
        let mut map = JsonMap::new();
        map.insert(WORKFLOW_RESULT_KEY.to_string(), report);
        map
    }

    fn undelivered_report() -> JsonValue {
        json!({
            "end": "handoff",
            "delivered": false,
            "last_turn": {"number": 2, "outcome": "ended", "class": "environmental",
                          "detail": "api error: 401", "retryable": false},
            "undelivered": {"branch": "feat/x", "worktree": "/w", "base": "main",
                            "unpushed_commits": [{"sha": "abc", "subject": "s"}],
                            "staged": ["a.txt"], "unstaged": [], "untracked": ["b.txt"]}
        })
    }

    #[test]
    fn a_report_that_delivered_nothing_yields_its_record() {
        let record = undelivered_build(&context(undelivered_report())).expect("a record");
        assert_eq!(record["branch"], "feat/x");
        assert_eq!(record["staged"], json!(["a.txt"]));
        assert_eq!(record["untracked"], json!(["b.txt"]));
        assert_eq!(record["unpushed_commits"][0]["sha"], "abc");
        assert_eq!(record["last_turn"]["class"], "environmental");
        assert_eq!(record["end"], "handoff");
        assert!(record["reason"].as_str().is_some_and(|r| !r.is_empty()));
    }

    #[test]
    fn the_report_may_be_a_json_string() {
        let text = JsonValue::String(undelivered_report().to_string());
        assert!(undelivered_build(&context(text)).is_some());
    }

    #[test]
    fn delivered_true_null_absent_or_unreadable_leave_the_result_alone() {
        for report in [
            json!({"delivered": true, "end": "ready"}),
            json!({"delivered": null}),
            json!({"end": "ready"}),
            json!({"delivered": "false"}),
            JsonValue::String("not json".into()),
            JsonValue::Null,
        ] {
            assert!(
                undelivered_build(&context(report.clone())).is_none(),
                "{report}"
            );
        }
        assert!(undelivered_build(&JsonMap::new()).is_none());
    }

    fn result_with(success: bool, report: JsonValue) -> RecipeRunResult {
        RecipeRunResult {
            success,
            context: context(report),
            ..RecipeRunResult::default()
        }
    }

    #[test]
    fn only_a_runner_success_failed_on_delivery_skips_classification() {
        let mut ok_runner = result_with(true, undelivered_report());
        assert!(apply_build_delivery(&mut ok_runner).is_some());
        assert!(!ok_runner.success);
        assert_eq!(
            ok_runner.extra[BUILD_DELIVERY_KEY]["runner_succeeded"],
            json!(true)
        );
        assert!(failed_only_on_delivery(&ok_runner));
        assert_eq!(pointer_delivery(&ok_runner), Some("undelivered"));

        // A step failed as well: that failure is classified as any other.
        let mut failed_runner = result_with(false, undelivered_report());
        assert!(apply_build_delivery(&mut failed_runner).is_some());
        assert!(!failed_only_on_delivery(&failed_runner));

        // No undelivered build: nothing to skip.
        let mut delivered = result_with(false, json!({"delivered": true}));
        assert!(apply_build_delivery(&mut delivered).is_none());
        assert!(!failed_only_on_delivery(&delivered));
    }

    fn unconfirmed_report() -> JsonValue {
        let mut report = undelivered_report();
        report["delivered"] = JsonValue::Null;
        report["end"] = json!("handoff");
        report["errors"] = json!(["pull request #7 could not be read (gh pr view exit 1)"]);
        report
    }

    #[test]
    fn delivery_null_keeps_the_outcome_and_records_why() {
        for runner_ok in [true, false] {
            let mut result = result_with(runner_ok, unconfirmed_report());
            let reason = apply_build_delivery(&mut result).expect("a reason");
            assert_eq!(result.success, runner_ok, "the outcome is unchanged");
            assert!(!failed_only_on_delivery(&result));
            let (recorded_reason, record) = recorded(&result).expect("recorded");
            assert_eq!(recorded_reason, reason);
            assert_eq!(record["delivered"], JsonValue::Null);
            assert_eq!(record["staged"], json!(["a.txt"]));
            assert_eq!(
                record["errors"],
                json!(["pull request #7 could not be read (gh pr view exit 1)"])
            );
            assert!(!reason.is_empty());
            assert_eq!(pointer_delivery(&result), Some("unconfirmed"));
        }
    }

    #[test]
    fn only_an_explicit_null_is_unconfirmed() {
        for report in [
            json!({"delivered": true}),
            json!({"delivered": false}),
            json!({"end": "ready"}),
            JsonValue::Null,
        ] {
            assert!(
                unconfirmed_delivery(&context(report.clone())).is_none(),
                "{report}"
            );
        }
        let mut result = result_with(true, json!({"end": "ready"}));
        assert!(apply_build_delivery(&mut result).is_none());
        assert!(result.extra.get(BUILD_DELIVERY_KEY).is_none());
        assert_eq!(pointer_delivery(&result), None);
    }

    #[test]
    fn a_record_with_missing_lists_has_empty_lists() {
        let record =
            undelivered_build(&context(json!({"delivered": false, "end": "none"}))).unwrap();
        for name in ["unpushed_commits", "staged", "unstaged", "untracked"] {
            assert_eq!(record[name], json!([]), "{name}");
        }
        assert_eq!(record["branch"], JsonValue::Null);
        assert_eq!(record["last_turn"], JsonValue::Null);
    }
}
