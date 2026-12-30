//! Issue #3931: checking, once, whether the event a paused run waits for has
//! happened.
//!
//! Four built-in kinds ship here. Any other kind is the name of a source the
//! user configured (`[await.sources.<name>]`, see [`super::sources`]). No
//! check sleeps, polls or retries: each runs at most one `gh` command or one
//! configured command and returns.

use std::io::{Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use super::limit::{GitHubLimit, LimitWords};
use super::record::current_euid;
use super::sources;
use crate::run_guidance::fs_safety::{DirState, dir_state};
use crate::run_guidance::pr_key::{
    parse_pr_url, parse_repo_slug, pr_guidance_dir, pr_key, state_root,
};
use crate::run_guidance::{GUIDANCE_DIR, is_entry_name};

/// The built-in event kinds.
pub(crate) const BUILTIN_KINDS: &[&str] = &["question", "answer", "pr-merge", "check"];
/// The most text of an answer file or comment passed on.
const MAX_ANSWER_TEXT: usize = 16 * 1024;
/// The most `gh` output read.
const MAX_GH_OUTPUT: u64 = 8 * 1024 * 1024;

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
    /// yet", and so is any GitHub read that meets the allowance's limit, so
    /// the run still pauses; in `recipe resume` both stay errors.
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
    let outcome = match kind {
        "question" => question(params, ctx),
        "answer" => answer(params),
        "pr-merge" => pr_merge(params),
        "check" => check_run(params),
        other if valid_kind_name(other) => sources::check(other, params),
        other => bail!("unknown event kind {other:?}"),
    };
    match outcome {
        Err(error) if ctx.pausing && error.is::<GitHubLimit>() => {
            Ok(unread_is_not_yet(kind, params, &error))
        }
        other => other,
    }
}

/// The check before a pause when GitHub's limit stopped its read: says so, and
/// takes it as "not yet".
pub(crate) fn unread_is_not_yet(kind: &str, params: &Value, error: &anyhow::Error) -> Outcome {
    report_unread(&read_of(kind, params), error);
    Outcome::NotYet
}

/// What the check of `kind` reads on GitHub, for a line about it.
fn read_of(kind: &str, params: &Value) -> String {
    match kind {
        "pr-merge" => {
            repo_and_number(params).map(|(repo, pr)| format!("https://github.com/{repo}/pull/{pr}"))
        }
        "check" => repo_of(params).and_then(|repo| {
            git_ref(params).map(|r| format!("https://github.com/{repo}/commit/{r}"))
        }),
        _ => Ok(params["comment_on"]
            .as_str()
            .unwrap_or_default()
            .to_string()),
    }
    .unwrap_or_default()
}

/// Says that a read before the pause failed and the run pauses all the same.
fn report_unread(what: &str, error: &anyhow::Error) {
    eprintln!(
        "{}",
        crate::run_guidance::sanitize::sanitize_line(&format!(
            "recipe await: the state of {what} could not be read ({error:#}); the run pauses, and recipe resume reads it again"
        ))
    );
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

/// The folders a `question` reads: the run's guidance folder and, when the
/// params or the record name a pull request, its guidance folder.
fn question_dirs(params: &Value, run_dir: &Path) -> Vec<PathBuf> {
    let mut dirs = vec![run_dir.join(GUIDANCE_DIR)];
    let target = params
        .get("target")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if let (Ok(pr), Ok(root)) = (parse_pr_url(target), state_root()) {
        dirs.push(pr_guidance_dir(
            &root,
            &pr_key(&pr.owner, &pr.repo, pr.number),
        ));
    }
    dirs
}

/// The newest guidance entry name in `dirs`, or empty.
pub(crate) fn newest_entry(dirs: &[PathBuf]) -> String {
    entries(dirs).max().unwrap_or_default()
}

fn entries(dirs: &[PathBuf]) -> impl Iterator<Item = String> + '_ {
    dirs.iter()
        .filter(|d| matches!(dir_state(d), Ok(DirState::Trusted)))
        .filter_map(|d| std::fs::read_dir(d).ok())
        .flat_map(|listing| listing.flatten())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|name| is_entry_name(name))
}

/// The guidance mark for a pause on `params`: the newest entry now.
pub(crate) fn guidance_mark_now(params: &Value, run_dir: &Path) -> String {
    newest_entry(&question_dirs(params, run_dir))
}

/// `question`: a guidance entry newer than the mark or, when the params name
/// `pr_end` (a drive's pull request), that pull request merged or closed:
/// the owner may answer a drive by merging or closing it. An answer that
/// comes for a pull request already merged or closed carries `pr_end` too,
/// so the resumed drive reads that end at entry.
fn question(params: &Value, ctx: &CheckCtx<'_>) -> Result<Outcome> {
    let dirs = question_dirs(params, ctx.run_dir);
    let url = params.get("pr_end").and_then(Value::as_str).unwrap_or("");
    if let Some(entry) = entries(&dirs)
        .filter(|name| name.as_str() > ctx.guidance_mark)
        .min()
    {
        let mut result = json!({"kind": "question", "entry": entry});
        // Unread, the answer stands alone: it is what the run waited for.
        if let Ok(Some(end)) = pr_end_of(url) {
            result["pr_end"] = end;
            result["pr"] = json!(url);
        }
        return Ok(Outcome::Occurred(result));
    }
    match pr_end_of(url) {
        Ok(Some(end)) => Ok(Outcome::Occurred(
            json!({"kind": "question", "pr_end": end, "pr": url}),
        )),
        Ok(None) => Ok(Outcome::NotYet),
        Err(error) if ctx.pausing => {
            report_unread(url, &error);
            Ok(Outcome::NotYet)
        }
        Err(error) => Err(error),
    }
}

/// `merged` or `closed` when GitHub reads the `pr_end` pull request so, and
/// `None` while it is open or when no `pr_end` is named.
fn pr_end_of(url: &str) -> Result<Option<Value>> {
    if url.is_empty() {
        return Ok(None);
    }
    let pr = parse_pr_url(url).map_err(|e| anyhow::anyhow!("question: pr_end: {e}"))?;
    let repo = format!("{}/{}", pr.owner, pr.repo);
    Ok(match pr_merge(&json!({"repo": repo, "pr": pr.number}))? {
        Outcome::Occurred(v) => Some(v["outcome"].clone()),
        Outcome::NotYet => None,
    })
}

/// `after` of an `answer` on a comment: absent, a comment id (a number or a
/// string of digits) or an RFC 3339 time. Anything else would match no
/// comment, and the run would wait for ever, so it is refused at pause time.
fn validate_after(after: Option<&Value>) -> Result<()> {
    match after {
        None | Some(Value::Null) => Ok(()),
        Some(Value::Number(n)) if n.as_u64().is_some() => Ok(()),
        Some(Value::String(s)) if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) => s
            .parse::<u64>()
            .map(|_| ())
            .map_err(|_| anyhow::anyhow!("answer: after {s:?} is not a comment id")),
        Some(Value::String(s)) if chrono::DateTime::parse_from_rfc3339(s).is_ok() => Ok(()),
        Some(other) => bail!("answer: after must be a comment id or an RFC 3339 time, not {other}"),
    }
}

/// `author` of an `answer` on a comment: absent, or a GitHub login.
fn validate_author(author: Option<&Value>) -> Result<()> {
    match author {
        None | Some(Value::Null) => Ok(()),
        Some(Value::String(s))
            if (1..=100).contains(&s.len())
                && s.bytes().all(|b| {
                    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'[' | b']')
                }) =>
        {
            Ok(())
        }
        Some(other) => bail!("answer: author must be a GitHub login, not {other}"),
    }
}

/// The comments on the pull request an `answer` names.
fn pr_comments(comment_on: &str) -> Result<Vec<Value>> {
    let pr = parse_pr_url(comment_on).map_err(|e| anyhow::anyhow!("answer: {e}"))?;
    let endpoint = format!(
        "repos/{}/{}/issues/{}/comments",
        pr.owner, pr.repo, pr.number
    );
    let pages = gh_json_pages(&["api", "--paginate", &endpoint])?;
    Ok(pages
        .iter()
        .filter_map(Value::as_array)
        .flatten()
        .cloned()
        .collect())
}

/// The params of an `answer` pause with the comment mark taken now: an
/// `answer` on `comment_on` with no `after` gets the newest comment id on
/// the pull request (0 when it has none), so only a comment written after
/// the pause answers it. The pull request always holds the run's own and
/// bot comments, which must not count. Other params are returned as given.
///
/// When the comments cannot be read for GitHub's limit, the params are
/// returned as given with that failure: the run pauses without reading them
/// again, and [`mark_missing`] marks the pause with its time.
pub(crate) fn answer_mark_now(
    kind: &str,
    params: &Value,
) -> Result<(Value, Option<anyhow::Error>)> {
    let text = |key: &str| params.get(key).and_then(Value::as_str).unwrap_or_default();
    let unmarked = matches!(params.get("after"), None | Some(Value::Null));
    if kind != "answer" || !text("path").is_empty() || text("comment_on").is_empty() || !unmarked {
        return Ok((params.clone(), None));
    }
    let comments = match pr_comments(text("comment_on")) {
        Ok(comments) => comments,
        Err(error) if error.is::<GitHubLimit>() => return Ok((params.clone(), Some(error))),
        Err(error) => return Err(error),
    };
    let newest = comments
        .iter()
        .filter_map(|c| c.get("id").and_then(Value::as_u64))
        .max()
        .unwrap_or(0);
    let mut marked = params.clone();
    if let Some(map) = marked.as_object_mut() {
        map.insert("after".to_string(), json!(newest));
    }
    Ok((marked, None))
}

/// The mark of a pause whose comments could not be read: `after` is
/// `paused_at`, the time of the pause, and `mark_missing` says so.
pub(crate) fn mark_missing(params: &mut Value, paused_at: &str) {
    if let Some(map) = params.as_object_mut() {
        map.insert("after".to_string(), json!(paused_at));
        map.insert("mark_missing".to_string(), json!(true));
    }
}

/// Whether `comment` was written by `author` (case-insensitive, as GitHub
/// logins are). With no author, every comment counts.
fn comment_by(comment: &Value, author: Option<&str>) -> bool {
    match author {
        None => true,
        Some(author) => comment
            .pointer("/user/login")
            .and_then(Value::as_str)
            .is_some_and(|login| login.eq_ignore_ascii_case(author)),
    }
}

/// `answer`: a file present, or a new comment on a pull request.
fn answer(params: &Value) -> Result<Outcome> {
    let text = |key: &str| params.get(key).and_then(Value::as_str).unwrap_or_default();
    if !text("path").is_empty() {
        return answer_file(Path::new(text("path")));
    }
    validate_after(params.get("after"))?;
    validate_author(params.get("author"))?;
    let after = params.get("after").cloned().unwrap_or(Value::Null);
    let author = params
        .get("author")
        .and_then(Value::as_str)
        .filter(|a| !a.is_empty());
    for comment in &pr_comments(text("comment_on"))? {
        if comment_is_after(comment, &after) && comment_by(comment, author) {
            let body = comment
                .get("body")
                .and_then(Value::as_str)
                .unwrap_or_default();
            return Ok(Outcome::Occurred(json!({
                "kind": "answer",
                "comment_id": comment.get("id"),
                "author": comment.pointer("/user/login"),
                "url": comment.get("html_url"),
                "text": truncate(body),
            })));
        }
    }
    Ok(Outcome::NotYet)
}

/// Whether `comment` comes after `after`: a comment id (number) or an
/// RFC 3339 time. With neither, every comment counts; `recipe await` always
/// sets a mark ([`answer_mark_now`]), so that is only a record written by
/// hand.
fn comment_is_after(comment: &Value, after: &Value) -> bool {
    match after {
        Value::Number(n) => comment
            .get("id")
            .and_then(Value::as_u64)
            .zip(n.as_u64())
            .is_some_and(|(id, mark)| id > mark),
        Value::String(s) if s.bytes().all(|b| b.is_ascii_digit()) && !s.is_empty() => comment
            .get("id")
            .and_then(Value::as_u64)
            .zip(s.parse::<u64>().ok())
            .is_some_and(|(id, mark)| id > mark),
        Value::String(s) if !s.is_empty() => {
            let Ok(mark) = chrono::DateTime::parse_from_rfc3339(s) else {
                return false;
            };
            comment
                .get("created_at")
                .and_then(Value::as_str)
                .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
                .is_some_and(|at| at > mark)
        }
        _ => true,
    }
}

fn truncate(text: &str) -> String {
    if text.len() <= MAX_ANSWER_TEXT {
        return text.to_string();
    }
    let mut end = MAX_ANSWER_TEXT;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_string()
}

/// An answer file counts only when it is a regular file of this user and
/// not a symlink.
fn answer_file(path: &Path) -> Result<Outcome> {
    if !path.is_absolute() {
        bail!("answer: path must be absolute");
    }
    let file = match std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Outcome::NotYet),
        Err(e) if e.raw_os_error() == Some(libc::ELOOP) => {
            bail!("answer: {} is a symlink; refused", path.display())
        }
        Err(e) => return Err(e).with_context(|| format!("answer: cannot open {}", path.display())),
    };
    let meta = file.metadata()?;
    if !meta.is_file() {
        bail!("answer: {} is not a regular file; refused", path.display());
    }
    if meta.uid() != current_euid() {
        bail!(
            "answer: {} is owned by another user; refused",
            path.display()
        );
    }
    let mut bytes = Vec::new();
    file.take(MAX_ANSWER_TEXT as u64).read_to_end(&mut bytes)?;
    Ok(Outcome::Occurred(json!({
        "kind": "answer",
        "path": path.display().to_string(),
        "text": String::from_utf8_lossy(&bytes),
    })))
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
fn pr_merge(params: &Value) -> Result<Outcome> {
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
    // #3628: GitHub can leave a finished check run marked in progress, so a
    // conclusion with a completion time finishes it too.
    let text = |run: &Value, key: &str| {
        run.get(key)
            .and_then(Value::as_str)
            .is_some_and(|value| !value.is_empty())
    };
    let done = runs.iter().all(|run| {
        run.get("status").and_then(Value::as_str) == Some("completed")
            || (text(run, "conclusion") && text(run, "completed_at"))
    });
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

/// Runs `gh` once and reads its stdout as one or more JSON values (a
/// paginated `gh api` prints one per page).
pub(crate) fn gh_json_pages(args: &[&str]) -> Result<Vec<Value>> {
    let mut child = Command::new("gh")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("cannot run gh")?;
    let stderr = child.stderr.take().context("gh stderr")?;
    let words = std::thread::spawn(move || pass_on(stderr));
    let mut out = Vec::new();
    child
        .stdout
        .take()
        .context("gh stdout")?
        .take(MAX_GH_OUTPUT)
        .read_to_end(&mut out)?;
    let status = child.wait()?;
    let words = words.join().unwrap_or_default();
    if !status.success() {
        let command = args.first().copied().unwrap_or_default().to_string();
        if words.is_limit(status) {
            return Err(GitHubLimit { command, status }.into());
        }
        bail!("gh {command} failed ({status})");
    }
    serde_json::Deserializer::from_slice(&out)
        .into_iter::<Value>()
        .collect::<Result<Vec<_>, _>>()
        .context("gh printed something that is not JSON")
}

/// Copies `from` to this process's standard error as it arrives and returns
/// what it said of the limit.
fn pass_on(mut from: impl Read) -> LimitWords {
    let mut words = LimitWords::default();
    let mut chunk = [0; 4096];
    loop {
        match from.read(&mut chunk) {
            Ok(0) => return words,
            Ok(n) => {
                // A closed standard error is no reason to lose the reading.
                let _ = std::io::stderr().write_all(&chunk[..n]);
                words.read(&chunk[..n]);
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return words,
        }
    }
}

#[cfg(test)]
#[path = "event_tests.rs"]
mod tests;
