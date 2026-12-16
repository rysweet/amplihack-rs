//! Issue #3931: the `answer` event: an answer file present, or a new
//! comment on a pull request.

use std::io::Read;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use super::event::Outcome;
use super::gh::gh_json_pages;
use super::record::current_euid;
use crate::run_guidance::pr_key::parse_pr_url;

/// The most text of an answer file or comment passed on.
const MAX_ANSWER_TEXT: usize = 16 * 1024;

/// `after` of an `answer` on a comment: absent, a comment id (a number or a
/// string of digits) or an RFC 3339 time. Anything else would match no
/// comment, and the run would wait for ever, so it is refused at pause time.
pub(super) fn validate_after(after: Option<&Value>) -> Result<()> {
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
pub(super) fn validate_author(author: Option<&Value>) -> Result<()> {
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
pub(crate) fn answer_mark_now(kind: &str, params: &Value) -> Result<Value> {
    let text = |key: &str| params.get(key).and_then(Value::as_str).unwrap_or_default();
    let unmarked = matches!(params.get("after"), None | Some(Value::Null));
    if kind != "answer" || !text("path").is_empty() || text("comment_on").is_empty() || !unmarked {
        return Ok(params.clone());
    }
    let newest = pr_comments(text("comment_on"))?
        .iter()
        .filter_map(|c| c.get("id").and_then(Value::as_u64))
        .max()
        .unwrap_or(0);
    let mut marked = params.clone();
    if let Some(map) = marked.as_object_mut() {
        map.insert("after".to_string(), json!(newest));
    }
    Ok(marked)
}

/// Whether `comment` was written by `author` (case-insensitive, as GitHub
/// logins are). With no author, every comment counts.
pub(super) fn comment_by(comment: &Value, author: Option<&str>) -> bool {
    match author {
        None => true,
        Some(author) => comment
            .pointer("/user/login")
            .and_then(Value::as_str)
            .is_some_and(|login| login.eq_ignore_ascii_case(author)),
    }
}

/// `answer`: a file present, or a new comment on a pull request.
pub(super) fn answer(params: &Value) -> Result<Outcome> {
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
pub(super) fn comment_is_after(comment: &Value, after: &Value) -> bool {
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
pub(super) fn answer_file(path: &Path) -> Result<Outcome> {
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
