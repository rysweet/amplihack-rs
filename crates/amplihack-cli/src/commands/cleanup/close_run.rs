//! Issue #3931: closing a run once its pull request is merged or closed, or
//! once it ends as a recorded hand-off (`amplihack recipe close-run`).
//!
//! For `merged` and `closed` it removes what the run owns: each worktree
//! line of the run's `owned-paths` that names a branch, then that local
//! branch, then (only when the named pull request is verified through `gh`
//! to be in that state, from this repository, with that head branch) the
//! remote head branch. A worktree with uncommitted changes, or with commits
//! that are on no remote and not the verified pull request head, is kept and
//! the reason recorded. `handoff` removes nothing.
//!
//! Every outcome appends one entry to `cleanup-record.json` with a `closed`
//! object, and removes the pause record. `recipe run` adopts the recorded
//! outcome in `run.json` when the run that called this ends in success; a
//! run with no live attempt has its `run.json` closed here.

use super::*;

/// The outcomes `close-run` accepts.
pub(crate) const CLOSE_OUTCOMES: [&str; 3] = ["merged", "closed", "handoff"];

/// The `closed` object of a cleanup record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Closed {
    pub outcome: String,
    pub closed_at: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub repo: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr: Option<u64>,
}

/// What `close-run` acts on. The caller has validated the run id and
/// checked that the folder is the run's own.
pub(crate) struct CloseRequest<'a> {
    pub run_dir: &'a Path,
    pub run_id: &'a str,
    pub outcome: &'a str,
    /// `owner/repo` and number of the run's pull request, when known.
    pub pr: Option<(String, u64)>,
    /// Whether to write `run.json` too (no attempt of the run is alive).
    pub write_run_json: bool,
}

/// The pull request as `gh` reads it.
#[derive(Debug, Default, PartialEq)]
pub(super) struct PrHead {
    pub state: String,
    pub head_branch: String,
    pub head_oid: String,
    pub cross_repository: bool,
}

fn read_pr(repo: &str, pr: u64) -> Result<PrHead> {
    let pages = crate::commands::recipe::await_answer::event::gh_json_pages(&[
        "pr",
        "view",
        &pr.to_string(),
        "--repo",
        repo,
        "--json",
        "state,headRefName,headRefOid,isCrossRepository",
    ])?;
    let v = pages.first().context("gh gave no pull request")?;
    let text = |key: &str| {
        v.get(key)
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string()
    };
    Ok(PrHead {
        state: text("state").to_ascii_uppercase(),
        head_branch: text("headRefName"),
        head_oid: text("headRefOid"),
        cross_repository: v
            .get("isCrossRepository")
            .and_then(|x| x.as_bool())
            .unwrap_or(true),
    })
}

/// Whether `head` is the run's pull request in the state `outcome` names,
/// from this repository, with `branch` as its head.
pub(super) fn pr_matches(head: &PrHead, outcome: &str, branch: &str) -> bool {
    let want = match outcome {
        "merged" => "MERGED",
        "closed" => "CLOSED",
        _ => return false,
    };
    head.state == want && !head.cross_repository && head.head_branch == branch
}

fn git_line(dir: &Path, args: &[&str]) -> Option<String> {
    let mut command = hardened_git();
    command.arg("-C").arg(dir).args(args);
    let output = crate::util::run_output_with_timeout(command, GIT_TIMEOUT).ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// Runs Git in `dir`. A local call keeps the sweep's limit; `None` (the
/// push that deletes the remote branch) has none: the project adds no time
/// limits, and a push that fails is recorded as kept.
fn git_ok(dir: &Path, args: &[&str], timeout: Option<Duration>) -> Result<()> {
    let mut command = hardened_git();
    command.arg("-C").arg(dir).args(args);
    let output = match timeout {
        Some(limit) => crate::util::run_output_with_timeout(command, limit)?,
        None => command.stdin(std::process::Stdio::null()).output()?,
    };
    if !output.status.success() {
        bail!("{}", sanitized_stderr_short(&output.stderr));
    }
    Ok(())
}

/// The folder, relative to a worktree, where the agent launcher writes its
/// own session files.
const RUNTIME_DIR: &str = ".claude/runtime/";

/// The untracked paths `git status` lists in `dir`, or `None` when Git
/// cannot answer or any change is not an untracked file.
fn untracked_only(dir: &Path) -> Option<Vec<String>> {
    let mut command = hardened_git();
    command
        .arg("-C")
        .arg(dir)
        .args(["status", "--porcelain=v1", "-z", "-uall"]);
    let output = crate::util::run_output_with_timeout(command, GIT_TIMEOUT).ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?;
    text.split('\0')
        .filter(|e| !e.is_empty())
        .map(|e| e.strip_prefix("?? ").map(str::to_string))
        .collect()
}

/// Removes the launcher's untracked session files from a worktree when they
/// are its only change, so that an otherwise clean worktree is removed
/// without `--force`. Anything else in the status leaves every file where
/// it is, and the caller's dirty check then keeps the worktree.
pub(super) fn clear_runtime_files(dir: &Path) {
    let Some(paths) = untracked_only(dir) else {
        return;
    };
    if paths.is_empty()
        || !paths
            .iter()
            .all(|p| p.starts_with(RUNTIME_DIR) && !p.split('/').any(|c| c == ".."))
    {
        return;
    }
    for p in &paths {
        let path = dir.join(p);
        // remove_file does not follow a final symlink. Git lists files under
        // a symlinked folder as the folder itself, which is outside the
        // runtime prefix and so was refused above.
        if fs::symlink_metadata(&path).is_ok_and(|m| !m.is_dir()) {
            let _ = fs::remove_file(&path);
        }
    }
}

fn item(kind: &str, path: &str, reason: Option<String>) -> RecordItem {
    RecordItem {
        kind: kind.to_string(),
        path: path.to_string(),
        size_bytes: None,
        reason,
    }
}

/// Removes one owned worktree and its branches. Pushes what it removed to
/// `removed` and what it kept, with the reason, to `skipped`.
fn close_worktree(
    owned: &OwnedPath,
    branch: &str,
    req: &CloseRequest<'_>,
    pr: Option<&PrHead>,
    removed: &mut Vec<RecordItem>,
    skipped: &mut Vec<RecordItem>,
) {
    let path = owned.path.display().to_string();
    let keep = |skipped: &mut Vec<RecordItem>, why: String| {
        skipped.push(item("run-worktree", &path, Some(why)));
    };
    let verified = pr.filter(|h| pr_matches(h, req.outcome, branch));
    let mut main = None;
    // Whether the worktree head was the verified pull request head. Only
    // then is the remote branch deleted: a branch ahead of it holds commits
    // the pull request does not keep.
    let mut at_pr_head = false;
    if is_real_dir(&owned.path) {
        let Some(m) = git_common_dir(&owned.path).and_then(|c| main_checkout(&c)) else {
            return keep(skipped, "its main checkout cannot be found".into());
        };
        if git_line(&owned.path, &["symbolic-ref", "--quiet", "--short", "HEAD"]).as_deref()
            != Some(branch)
        {
            return keep(skipped, format!("it no longer has {branch} checked out"));
        }
        clear_runtime_files(&owned.path);
        if git_has_dirty_state(&owned.path) {
            return keep(skipped, "it has uncommitted changes".into());
        }
        // The verified pull request keeps its head commit, so a head that
        // is that commit is safe even once the remote branch is gone.
        let head = git_line(&owned.path, &["rev-parse", "--verify", "HEAD"]);
        let is_pr_head = verified.is_some_and(|h| {
            !h.head_oid.is_empty() && head.as_deref() == Some(h.head_oid.as_str())
        });
        if !is_pr_head && let Some(reason) = unpushed_reason(&owned.path) {
            return keep(skipped, reason);
        }
        at_pr_head = is_pr_head;
        if let Err(error) = git_ok(&m, &["worktree", "remove", "--", &path], Some(GIT_TIMEOUT)) {
            return keep(skipped, format!("git worktree remove failed: {error:#}"));
        }
        removed.push(item("run-worktree", &path, None));
        main = Some(m);
    } else if fs::symlink_metadata(&owned.path).is_ok() {
        return keep(skipped, "it is not a real folder".into());
    }
    // The branch is deleted from the checkout the worktree belonged to. A
    // worktree that was already gone leaves no checkout to ask, so its
    // branch is left to the sweep.
    let Some(main) = main else {
        skipped.push(item(
            "run-branch",
            branch,
            Some("its worktree was already gone".into()),
        ));
        return;
    };
    match git_ok(&main, &["branch", "-D", "--", branch], Some(GIT_TIMEOUT)) {
        Ok(()) => removed.push(item("run-branch", branch, None)),
        Err(error) => skipped.push(item("run-branch", branch, Some(format!("{error:#}")))),
    }
    let Some(verified) = verified else {
        let why = match (&req.pr, pr) {
            (None, _) => "no pull request was named".to_string(),
            (Some(_), None) => "the pull request could not be read".to_string(),
            (Some(_), Some(_)) => format!("the pull request is not {} with this head", req.outcome),
        };
        skipped.push(item("remote-branch", branch, Some(why)));
        return;
    };
    if !at_pr_head {
        let why = "the worktree head was not the pull request head, so the remote branch keeps \
                   its commits";
        skipped.push(item("remote-branch", branch, Some(why.into())));
        return;
    }
    let remote = git_line(
        &main,
        &["config", "--get", &format!("branch.{branch}.remote")],
    )
    .filter(|r| !r.is_empty() && !r.starts_with('-'))
    .unwrap_or_else(|| "origin".to_string());
    // The lease deletes the remote branch only while it is still at the
    // verified head; a push to it since then makes the delete fail, and the
    // branch is kept.
    let spec = format!(":refs/heads/{branch}");
    let lease = format!(
        "--force-with-lease=refs/heads/{branch}:{}",
        verified.head_oid
    );
    match git_ok(&main, &["push", &lease, &remote, &spec], None) {
        Ok(()) => removed.push(item("remote-branch", branch, None)),
        // GitHub may have deleted it already at merge.
        Err(error) if format!("{error:#}").contains("remote ref does not exist") => removed.push(
            item("remote-branch", branch, Some("already deleted".into())),
        ),
        Err(error) => {
            let why = format!(
                "the delete with a lease on {} failed: {error:#}",
                verified.head_oid
            );
            skipped.push(item("remote-branch", branch, Some(why)));
        }
    }
}

/// Closes the run. Returns the record entry it appended, as JSON.
pub(crate) fn close_run(req: &CloseRequest<'_>) -> Result<serde_json::Value> {
    if !CLOSE_OUTCOMES.contains(&req.outcome) {
        bail!("outcome must be one of {}", CLOSE_OUTCOMES.join(", "));
    }
    let mut removed = Vec::new();
    let mut skipped = Vec::new();
    if req.outcome != "handoff" {
        let pr = req
            .pr
            .as_ref()
            .and_then(|(repo, n)| match read_pr(repo, *n) {
                Ok(head) => Some(head),
                Err(error) => {
                    eprintln!(
                        "{}",
                        crate::run_guidance::sanitize::sanitize_line(&format!(
                            "recipe close-run: cannot read the pull request: {error:#}"
                        ))
                    );
                    None
                }
            });
        let owned = read_owned_paths(req.run_dir).unwrap_or_default();
        for o in owned.iter().filter(|o| o.kind == OwnedKind::Worktree) {
            match o.branch.as_deref().filter(|b| is_valid_branch(b)) {
                Some(branch) => {
                    close_worktree(o, branch, req, pr.as_ref(), &mut removed, &mut skipped)
                }
                None => skipped.push(item(
                    "run-worktree",
                    &o.path.display().to_string(),
                    Some("owned-paths names no valid branch for it".into()),
                )),
            }
        }
    }
    let closed = Closed {
        outcome: req.outcome.to_string(),
        closed_at: now_rfc3339(),
        repo: req.pr.as_ref().map(|(r, _)| r.clone()).unwrap_or_default(),
        pr: req.pr.as_ref().map(|(_, n)| *n),
    };
    append_record(req.run_dir, req.run_id, &closed, removed, skipped)?;
    for name in ["await.json", "await-context.json"] {
        match fs::remove_file(req.run_dir.join(name)) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                return Err(error).with_context(|| format!("cannot remove {name}"));
            }
            _ => {}
        }
    }
    if req.write_run_json {
        let mut report = RunReport::read(req.run_dir)?;
        report.outcome = req.outcome.to_string();
        if report.ended_at.as_deref().is_none_or(str::is_empty) {
            report.ended_at = Some(closed.closed_at.clone());
        }
        let mut bytes = serde_json::to_vec_pretty(&report)?;
        bytes.push(b'\n');
        write_atomic_0600(&req.run_dir.join(RUN_JSON), &bytes)?;
    }
    let record = read_record(req.run_dir)?;
    let last = record.sweeps.last().context("the record has no entry")?;
    Ok(serde_json::to_value(last)?)
}

fn read_record(run_dir: &Path) -> Result<CleanupRecord> {
    let bytes = read_capped_nofollow(&run_dir.join(CLEANUP_RECORD), RECORD_MAX_BYTES)?;
    Ok(serde_json::from_slice(&bytes)?)
}

fn append_record(
    run_dir: &Path,
    run_id: &str,
    closed: &Closed,
    removed: Vec<RecordItem>,
    skipped: Vec<RecordItem>,
) -> Result<()> {
    let mut record = match read_record(run_dir) {
        Ok(record) => record,
        Err(_) if fs::symlink_metadata(run_dir.join(CLEANUP_RECORD)).is_err() => CleanupRecord {
            run_id: run_id.to_string(),
            sweeps: Vec::new(),
        },
        Err(error) => return Err(error).context("cannot read cleanup-record.json"),
    };
    record.run_id = run_id.to_string();
    record.sweeps.push(RecordSweep {
        cleaned_at: closed.closed_at.clone(),
        removed,
        skipped,
        closed: Some(closed.clone()),
    });
    let mut bytes = serde_json::to_vec_pretty(&record)?;
    bytes.push(b'\n');
    write_atomic_0600(&run_dir.join(CLEANUP_RECORD), &bytes)
}

/// The outcome the newest `close-run` entry recorded, or `None`. It is
/// what `recipe run` writes to `run.json` for a run that ends in
/// success after it closed itself.
pub(crate) fn closed_outcome(run_dir: &Path) -> Option<String> {
    let record = read_record(run_dir).ok()?;
    let closed = record.sweeps.iter().rev().find_map(|s| s.closed.as_ref())?;
    CLOSE_OUTCOMES
        .contains(&closed.outcome.as_str())
        .then(|| closed.outcome.clone())
}

#[cfg(test)]
#[path = "tests_close_run.rs"]
mod tests;
