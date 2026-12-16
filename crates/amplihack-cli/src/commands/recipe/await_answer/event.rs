//! Issue #3931: checking, once, whether the event a paused run waits for has
//! happened.
//!
//! Four built-in kinds ship here: `question` ([`super::question`]), `answer`
//! ([`super::answer`]), `pr-merge` and `check`. Any other kind is the name of a source the
//! user configured (`[await.sources.<name>]`, see [`super::sources`]). No
//! check sleeps, polls or retries: each runs at most one `gh` command or one
//! configured command and returns.

use std::path::Path;

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use super::answer::{answer, validate_after, validate_author};
use super::gh::gh_json_pages;
use super::question::question;
use super::sources;
use crate::run_guidance::pr_key::{parse_pr_url, parse_repo_slug};

/// The built-in event kinds.
pub(crate) const BUILTIN_KINDS: &[&str] = &["question", "answer", "pr-merge", "check"];

/// The result of one check.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Outcome {
    /// The event happened. The value is passed to the resumed run as
    /// `await_result`.
    Occurred(Value),
    /// Not yet.
    NotYet,
}

/// What a check may read besides the params.
pub(crate) struct CheckCtx<'a> {
    pub run_dir: &'a Path,
    pub guidance_mark: &'a str,
    /// The check is the one `recipe await` makes before it writes the pause
    /// record. A `question`'s `pr_end` that `gh` cannot read is then "not
    /// yet", so the run still pauses; in `recipe resume` it stays an error.
    pub pausing: bool,
}

/// Whether `kind` is a usable kind name: a built-in kind or a source name.
pub(crate) fn valid_kind_name(kind: &str) -> bool {
    (1..=64).contains(&kind.len())
        && kind.as_bytes()[0].is_ascii_lowercase()
        && kind
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'))
}

/// Checks the event once.
pub(crate) fn check_once(kind: &str, params: &Value, ctx: &CheckCtx<'_>) -> Result<Outcome> {
    if !params.is_object() {
        bail!("event params must be a JSON object");
    }
    match kind {
        "question" => question(params, ctx),
        "answer" => answer(params),
        "pr-merge" => pr_merge(params),
        "check" => check_run(params),
        other if valid_kind_name(other) => sources::check(other, params),
        other => bail!("unknown event kind {other:?}"),
    }
}

/// Checks that `params` suit `kind` before a run pauses on it, so a bad
/// pause fails at once instead of waiting forever.
pub(crate) fn validate(kind: &str, params: &Value) -> Result<()> {
    let text = |key: &str| params.get(key).and_then(Value::as_str).unwrap_or_default();
    match kind {
        "question" => match params.get("pr_end").and_then(Value::as_str) {
            None | Some("") => Ok(()),
            Some(url) => parse_pr_url(url)
                .map(|_| ())
                .map_err(|e| anyhow::anyhow!("question: pr_end: {e}")),
        },
        "answer" => {
            if !text("path").is_empty() {
                let path = Path::new(text("path"));
                if !path.is_absolute() {
                    bail!("answer: path must be absolute");
                }
                Ok(())
            } else if !text("comment_on").is_empty() {
                parse_pr_url(text("comment_on")).map_err(|e| anyhow::anyhow!("answer: {e}"))?;
                validate_after(params.get("after"))?;
                validate_author(params.get("author"))?;
                Ok(())
            } else {
                bail!("answer: give path or comment_on")
            }
        }
        "pr-merge" => repo_and_number(params).map(|_| ()),
        "check" => {
            repo_of(params)?;
            git_ref(params)?;
            Ok(())
        }
        other if !valid_kind_name(other) => bail!("unknown event kind {other:?}"),
        other => sources::command_for(other).map(|_| ()),
    }
}

fn repo_of(params: &Value) -> Result<String> {
    let repo = params
        .get("repo")
        .and_then(Value::as_str)
        .unwrap_or_default();
    // A leading `-` could be read by `gh` as an option.
    parse_repo_slug(repo)
        .filter(|(owner, _)| !owner.starts_with('-'))
        .map(|(owner, name)| format!("{owner}/{name}"))
        .with_context(|| format!("repo must be <owner>/<name>, not {repo:?}"))
}

pub(crate) fn repo_and_number(params: &Value) -> Result<(String, u64)> {
    let repo = repo_of(params)?;
    let pr = match params.get("pr") {
        Some(Value::Number(n)) => n.as_u64(),
        Some(Value::String(s)) if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) => {
            s.parse().ok()
        }
        _ => None,
    }
    .filter(|n| *n > 0)
    .context("pr must be a pull request number")?;
    Ok((repo, pr))
}

/// A git ref or SHA that cannot be read as an option or leave the path.
fn git_ref(params: &Value) -> Result<String> {
    let r = params
        .get("ref")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let ok = (1..=255).contains(&r.len())
        && !r.starts_with(['-', '/', '.'])
        && !r.contains("..")
        && r.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'/'));
    if !ok {
        bail!("ref must be a branch name or commit SHA, not {r:?}");
    }
    Ok(r.to_string())
}

/// `pr-merge`: the pull request merged (or closed).
pub(super) fn pr_merge(params: &Value) -> Result<Outcome> {
    let (repo, pr) = repo_and_number(params)?;
    let pages = gh_json_pages(&[
        "pr",
        "view",
        &pr.to_string(),
        "--repo",
        &repo,
        "--json",
        "state",
    ])?;
    let state = pages
        .first()
        .and_then(|v| v.get("state"))
        .and_then(Value::as_str)
        .map(str::to_ascii_uppercase)
        .context("pr-merge: gh gave no state")?;
    Ok(match state.as_str() {
        "MERGED" => Outcome::Occurred(
            json!({"kind": "pr-merge", "outcome": "merged", "repo": repo, "pr": pr}),
        ),
        "CLOSED" => Outcome::Occurred(
            json!({"kind": "pr-merge", "outcome": "closed", "repo": repo, "pr": pr}),
        ),
        _ => Outcome::NotYet,
    })
}

/// `check`: the check runs on a ref (the one named, or all) have concluded.
fn check_run(params: &Value) -> Result<Outcome> {
    let repo = repo_of(params)?;
    let r = git_ref(params)?;
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let endpoint = format!("repos/{repo}/commits/{r}/check-runs");
    let pages = gh_json_pages(&["api", "--paginate", &endpoint])?;
    let runs: Vec<&Value> = pages
        .iter()
        .filter_map(|page| page.get("check_runs").and_then(Value::as_array))
        .flatten()
        .filter(|run| name.is_empty() || run.get("name").and_then(Value::as_str) == Some(name))
        .collect();
    if runs.is_empty() {
        return Ok(Outcome::NotYet);
    }
    let done = runs
        .iter()
        .all(|run| run.get("status").and_then(Value::as_str) == Some("completed"));
    if !done {
        return Ok(Outcome::NotYet);
    }
    let conclusions: Vec<Value> = runs
        .iter()
        .map(|run| json!({"name": run.get("name"), "conclusion": run.get("conclusion")}))
        .collect();
    Ok(Outcome::Occurred(
        json!({"kind": "check", "ref": r, "checks": conclusions}),
    ))
}

#[cfg(test)]
#[path = "event_tests.rs"]
mod tests;
