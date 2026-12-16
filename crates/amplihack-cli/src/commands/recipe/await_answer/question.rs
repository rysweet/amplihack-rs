//! Issue #3931: the `question` event: a guidance entry newer than the
//! pause's mark, or the drive's pull request (`pr_end`) merged or closed.

use std::path::{Path, PathBuf};

use anyhow::Result;
use serde_json::{Value, json};

use super::event::{CheckCtx, Outcome, pr_merge};
use crate::run_guidance::fs_safety::{DirState, dir_state};
use crate::run_guidance::pr_key::{parse_pr_url, pr_guidance_dir, pr_key, state_root};
use crate::run_guidance::{GUIDANCE_DIR, is_entry_name};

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
pub(super) fn question(params: &Value, ctx: &CheckCtx<'_>) -> Result<Outcome> {
    let dirs = question_dirs(params, ctx.run_dir);
    let url = params.get("pr_end").and_then(Value::as_str).unwrap_or("");
    if let Some(entry) = entries(&dirs)
        .filter(|name| name.as_str() > ctx.guidance_mark)
        .min()
    {
        let mut result = json!({"kind": "question", "entry": entry});
        match pr_end_of(url) {
            Ok(Some(end)) => {
                result["pr_end"] = end;
                result["pr"] = json!(url);
            }
            Ok(None) => {}
            // At pause time the answer stands alone. A resume is refused
            // instead: without this reading a drive whose pull request was
            // closed would build again.
            Err(_) if ctx.pausing => {}
            Err(error) => return Err(error),
        }
        return Ok(Outcome::Occurred(result));
    }
    match pr_end_of(url) {
        Ok(Some(end)) => Ok(Outcome::Occurred(
            json!({"kind": "question", "pr_end": end, "pr": url}),
        )),
        Ok(None) => Ok(Outcome::NotYet),
        Err(error) if ctx.pausing => {
            eprintln!(
                "{}",
                crate::run_guidance::sanitize::sanitize_line(&format!(
                    "recipe await: the state of {url} could not be read ({error:#}); the run pauses, and recipe resume reads it again"
                ))
            );
            Ok(Outcome::NotYet)
        }
        Err(error) => Err(error),
    }
}

/// `merged` or `closed` when GitHub reads the `pr_end` pull request so, and
/// `None` while it is open or when no `pr_end` is named.
pub(super) fn pr_end_of(url: &str) -> Result<Option<Value>> {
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
