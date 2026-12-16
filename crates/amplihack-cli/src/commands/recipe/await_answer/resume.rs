//! Issue #3931: `amplihack recipe resume <run_id | record path> [--json]`.
//!
//! It reads the pause record with every check of [`record::read_record`],
//! refuses while an attempt of the run is alive, and checks the event once.
//! Not yet: it exits [`PAUSED_EXIT`], leaves the record as it is and starts
//! nothing. Occurred: it starts the recorded recipe again through the normal
//! `recipe run` path, in the same run folder and so under the same run id,
//! with the saved context and `await_result`. The record is removed once the
//! new attempt is recorded in `run.json` ([`consume_record`]), which first
//! keeps the answer in the answered-pause record ([`super::answered`]).
//!
//! The run folder is pinned only here, in this process ([`pinned_run_id`]).
//! No environment variable or context key can pin it, so nothing else can
//! start a run in another run's folder.
//!
//! A run whose process died before it could pause or end (killed, out of
//! memory, a reboot) has no pause record. `recipe resume <run_id>` starts it
//! again too ([`resume_dead`]) when its `run.json` is unfinished, no attempt
//! is alive, and it still holds the `resume-context.json` `recipe run`
//! writes when it starts and removes only when the run ends. Nothing is
//! checked first: the resumed run gets
//! `await_result={"event":"occurred","kind":"process-died","result":{...}}`.
//!
//! Starting a resume is a single claim: before it reads the record or checks
//! anything, `recipe resume` takes an exclusive, non-blocking `flock` on
//! `resume.lock` in the run folder ([`claim_run`]) and holds it until its
//! process exits, so through the event check, the reopen of `run.json` and
//! the whole resumed attempt. A second `recipe resume` of the same run, from
//! another waker or a repeated notification, fails to take it and exits 1
//! with "already being resumed"; it reads nothing and starts nothing. The
//! kernel drops the lock when the holder exits, however it exits.
//!
//! Stored context never grants merge authority: for a drive recipe the
//! resumed run is always started with `no_merge=true`, and every key the
//! runner writes for itself is left out.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context, Result, bail};
use serde_json::{Map, Value, json};

use super::PAUSED_EXIT;
use super::event::{CheckCtx, Outcome, check_once};
pub(crate) use super::liveness::attempt_alive;
use super::record::{
    AWAIT_CONTEXT_FILE, AWAIT_FILE, AwaitRecord, MAX_CONTEXT_BYTES, RESUME_CONTEXT_FILE,
    RecordError, current_euid, read_record,
};
use super::resume_inputs::{ResumeInputs, resume_context};
use crate::command_error::{exit_code, exit_error};
use crate::commands::cleanup::run_dir::{
    RunReport, read_capped_nofollow, read_capped_nofollow_with_metadata,
};
use crate::commands::recipe::run_id::validate_run_id;
use crate::run_guidance::sanitize::sanitize_line;

static PINNED_RUN_ID: OnceLock<String> = OnceLock::new();
/// The claimed `resume.lock`, held open (and so locked) until the process
/// exits.
static CLAIM: OnceLock<std::fs::File> = OnceLock::new();
/// The lock file a resume claims in the run folder.
pub(crate) const RESUME_LOCK_FILE: &str = "resume.lock";
static RECORD_CONSUMED: AtomicBool = AtomicBool::new(false);
/// The pause identity and `await_result` this resume answers, kept for
/// [`consume_record`]. Unset for a run whose process died.
static ANSWER: OnceLock<(Value, Value)> = OnceLock::new();

/// The run id `recipe resume` pinned in this process, or `None`.
pub(crate) fn pinned_run_id() -> Option<&'static str> {
    PINNED_RUN_ID.get().map(String::as_str)
}

/// Records the answer of the resumed run (issue #3951), then removes its
/// pause record and saved context, once, after the relaunched attempt is
/// recorded. A no-op in any other run. When the answer cannot be recorded,
/// the pause record stays, so the run can be resumed again.
pub(crate) fn consume_record(run_dir: &Path) -> Result<()> {
    let Some(run_id) = pinned_run_id() else {
        return Ok(());
    };
    if run_dir.file_name().and_then(|n| n.to_str()) != Some(run_id)
        || RECORD_CONSUMED.swap(true, Ordering::SeqCst)
    {
        return Ok(());
    }
    if let Some((pause_for, value)) = ANSWER.get() {
        super::answered::append(run_dir, pause_for, value)
            .context("cannot record the answer of the pause")?;
    }
    for name in [AWAIT_FILE, AWAIT_CONTEXT_FILE] {
        if let Err(error) = std::fs::remove_file(run_dir.join(name))
            && error.kind() != std::io::ErrorKind::NotFound
        {
            eprintln!(
                "{}",
                sanitize_line(&format!("recipe resume: cannot remove {name}: {error}"))
            );
        }
    }
    Ok(())
}

/// Whether the run folder holds a pause record: a step of this attempt
/// paused the run.
pub(crate) fn paused_in(run_dir: &Path) -> bool {
    std::fs::symlink_metadata(run_dir.join(AWAIT_FILE)).is_ok_and(|m| m.file_type().is_file())
}

/// Why a resume could not claim its run.
#[derive(Debug)]
pub(crate) enum ClaimError {
    /// Another process holds the claim.
    Held,
    Io(std::io::Error),
}

/// Takes `resume.lock` in `run_dir` without blocking: a regular file of
/// this user, opened without following a link, created private.
pub(crate) fn try_claim(run_dir: &Path) -> std::result::Result<std::fs::File, ClaimError> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let path = run_dir.join(RESUME_LOCK_FILE);
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&path)
        .map_err(ClaimError::Io)?;
    let meta = file.metadata().map_err(ClaimError::Io)?;
    if !meta.file_type().is_file() || meta.uid() != current_euid() {
        return Err(ClaimError::Io(std::io::Error::other(
            "not a regular file of this user",
        )));
    }
    match fs4::fs_std::FileExt::try_lock_exclusive(&file) {
        Ok(true) => Ok(file),
        Ok(false) => Err(ClaimError::Held),
        Err(error) => Err(ClaimError::Io(error)),
    }
}

/// Claims the run for this process until it exits (see the module docs).
fn claim_run(run_dir: &Path, run_id: &str) -> Result<()> {
    // One run per process: `resume` may already hold it on the way to
    // `resume_dead`.
    if CLAIM.get().is_some() {
        return Ok(());
    }
    match try_claim(run_dir) {
        Ok(file) => {
            if CLAIM.set(file).is_err() {
                bail!("a run is already claimed in this process");
            }
            Ok(())
        }
        Err(ClaimError::Held) => {
            bail!("run {run_id} is already being resumed by another process; nothing was started")
        }
        Err(ClaimError::Io(error)) => Err(error).with_context(|| {
            format!(
                "cannot claim {} to resume run {run_id}",
                run_dir.join(RESUME_LOCK_FILE).display()
            )
        }),
    }
}

/// `amplihack recipe resume`.
pub fn run_resume(target: &str, json_out: bool) -> Result<()> {
    match resume(target, json_out) {
        Ok(()) => Ok(()),
        Err(error) if exit_code(&error).is_some() => Err(error),
        Err(error) => {
            eprintln!("{}", sanitize_line(&format!("recipe resume: {error:#}")));
            Err(exit_error(1))
        }
    }
}

/// The run folder and record path named by `target`: a run id under the
/// work root, or the path of an `await.json`.
fn locate(target: &str) -> Result<(PathBuf, PathBuf)> {
    if target.contains('/') {
        let path = PathBuf::from(target);
        if !path.is_absolute() || path.file_name().and_then(|n| n.to_str()) != Some(AWAIT_FILE) {
            bail!("a record path must be the absolute path of an {AWAIT_FILE}");
        }
        let run_dir = path.parent().context("record path has no folder")?;
        return Ok((run_dir.to_path_buf(), path));
    }
    if !validate_run_id(target) {
        bail!("invalid recipe run id");
    }
    let root = crate::commands::cleanup::work_root::resolve_from_env()?;
    let run_dir = root.runs_dir().join(target);
    let record = run_dir.join(AWAIT_FILE);
    Ok((run_dir, record))
}

/// The saved context, read with the same checks as the record.
fn saved_context(run_dir: &Path, record: &AwaitRecord) -> Result<Map<String, Value>> {
    if record.resume.context_file.is_empty() {
        return Ok(Map::new());
    }
    let path = run_dir.join(AWAIT_CONTEXT_FILE);
    let bytes = read_capped_nofollow(&path, MAX_CONTEXT_BYTES)
        .with_context(|| format!("cannot read {}", path.display()))?;
    match serde_json::from_slice(&bytes) {
        Ok(Value::Object(map)) => Ok(map),
        _ => bail!("{} is not one JSON object", path.display()),
    }
}

/// Whether the recipe is one of the drive recipes that carry merge
/// authority.
fn is_drive(recipe: &str, working_dir: &Path) -> Result<bool> {
    let bundle_root = super::super::resolve::select_bundle_root(working_dir)?;
    let path = super::super::resolve::resolve_recipe_path_with_bundle(
        recipe,
        working_dir,
        bundle_root.as_deref(),
    )?;
    let doc = super::super::parse_recipe_from_path(&path)?;
    Ok(crate::commands::orch::autodrive::trusted::applies(
        &doc.name,
    ))
}

fn report_line(json_out: bool, value: Value, line: String) {
    if json_out {
        println!("{value}");
    } else {
        println!("{}", sanitize_line(&line));
    }
}

/// Reads `resume-context.json` of a dead run with the checks of a pause
/// record: a regular file of this user, not a symlink, private, capped.
fn dead_run_inputs(run_dir: &Path) -> Result<Map<String, Value>> {
    use std::os::unix::fs::MetadataExt;
    let path = run_dir.join(RESUME_CONTEXT_FILE);
    let (bytes, meta) = match read_capped_nofollow_with_metadata(&path, MAX_CONTEXT_BYTES) {
        Ok(read) => read,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => bail!(
            "run {} has no {AWAIT_FILE} and no {RESUME_CONTEXT_FILE}; it was not paused and \
             cannot be resumed",
            run_dir.display()
        ),
        Err(e) => return Err(e).with_context(|| format!("refusing {}", path.display())),
    };
    if meta.uid() != current_euid() {
        bail!("refusing {}: owned by another user", path.display());
    }
    if meta.mode() & 0o077 != 0 {
        bail!(
            "refusing {}: readable or writable by others",
            path.display()
        );
    }
    match serde_json::from_slice(&bytes) {
        Ok(Value::Object(map)) => Ok(map),
        _ => bail!("{} is not one JSON object", path.display()),
    }
}

/// The recipe to start again (issue #3951): the file the run was started
/// from, when it saved one, else `by_name`. A saved file that is gone is an
/// error: a recipe found by name may be another one.
fn recipe_to_start(run_dir: &Path, run_id: &str, by_name: &str) -> Result<String> {
    let Some(path) = super::record::read_resume_recipe(run_dir)? else {
        return Ok(by_name.to_string());
    };
    let shown = path.display();
    match std::fs::metadata(&path) {
        Ok(meta) if meta.is_file() => Ok(path.to_string_lossy().into_owned()),
        Ok(_) => bail!("run {run_id} was started from {shown}, which is not a file now"),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => bail!(
            "run {run_id} was started from the recipe file {shown}, which no longer exists; \
             nothing was started. Put the file back and resume again"
        ),
        Err(error) => Err(error)
            .with_context(|| format!("cannot read the recipe file {shown} of run {run_id}")),
    }
}

/// A run whose process died with no pause record: started again in its own
/// folder from `run.json` (recipe, working folder) and `resume-context.json`
/// (the operator's inputs), when `run.json` is unfinished and no attempt is
/// alive. A run that ended, or that never saved its inputs, is refused.
fn resume_dead(run_dir: &Path, run_id: String, json_out: bool) -> Result<()> {
    super::record::check_run_dir(run_dir)?;
    claim_run(run_dir, &run_id)?;
    let report = RunReport::read(run_dir)
        .with_context(|| format!("run {run_id} has no {AWAIT_FILE} and no readable run.json"))?;
    if report.run_id != run_id {
        bail!("run.json names run {:?}, not its folder", report.run_id);
    }
    if let Some(ended) = &report.ended_at {
        bail!(
            "run {run_id} ended at {ended} ({}) and is not paused; there is nothing to resume",
            report.outcome
        );
    }
    if attempt_alive(run_dir) {
        bail!("run {run_id} has a live attempt; it is not paused");
    }
    if report.recipe.is_empty() {
        bail!("run.json of run {run_id} names no recipe to resume");
    }
    let saved = dead_run_inputs(run_dir)?;
    let recipe = recipe_to_start(run_dir, &run_id, &report.recipe)?;
    let working_dir = match report.cwd.as_str() {
        "" => std::env::current_dir().context("no working directory")?,
        dir => PathBuf::from(dir),
    };
    let drive = is_drive(&recipe, &working_dir)?;
    let result = json!({
        "kind": "process-died",
        "pid": report.pid,
        "started_at": report.started_at,
    });
    let pr = super::failed_drive::run_pr(run_dir);
    let await_result = super::occurred_value(
        "process-died",
        result.clone(),
        super::record::pause_identity("process-died", "", &json!({})),
    );
    let context = resume_context(&ResumeInputs {
        saved: &saved,
        autodrive_state_dir: "",
        result: &await_result,
        drive,
        pr: pr.as_ref(),
    });
    report_line(
        json_out,
        json!({"event": "process-died", "run_id": run_id, "result": result,
               "recipe": recipe}),
        format!("run {run_id}: its process died before it ended; resuming {recipe}"),
    );
    start_again(run_id, &recipe, &context, &working_dir)
}

/// Pins the run folder in this process and starts the recipe again there.
fn start_again(run_id: String, recipe: &str, context: &[String], working_dir: &Path) -> Result<()> {
    if PINNED_RUN_ID.set(run_id).is_err() {
        bail!("a run is already pinned in this process");
    }
    super::super::run_recipe_fresh(
        recipe,
        context,
        false,
        false,
        "table",
        Some(&working_dir.to_string_lossy()),
        None,
        &crate::commands::governor::GovernorArgs::default(),
        false,
    )
}

fn resume(target: &str, json_out: bool) -> Result<()> {
    let (run_dir, record_path) = locate(target)?;
    let run_id = run_dir
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_string();
    // The claim comes first, so the record and every check below are read
    // by the one process that may start the run. A folder that does not
    // exist holds nothing to claim; the record read reports it missing.
    if std::fs::symlink_metadata(&run_dir).is_ok() {
        super::record::check_run_dir(&run_dir)?;
        claim_run(&run_dir, &run_id)?;
    }
    let record = match read_record(&record_path) {
        Ok(record) => record,
        // No pause record: a run whose process died may still be resumed.
        Err(RecordError::Missing(_)) if !target.contains('/') => {
            return resume_dead(&run_dir, run_id, json_out);
        }
        Err(error) => return Err(anyhow::Error::from(error)),
    };
    if record.run_id != run_id {
        bail!("the record names run {:?}, not its folder", record.run_id);
    }
    if attempt_alive(&run_dir) {
        bail!("run {run_id} has a live attempt; it is not paused");
    }
    let ctx = CheckCtx {
        run_dir: &run_dir,
        guidance_mark: &record.resume.guidance_mark,
        pausing: false,
    };
    let result = match check_once(&record.event.kind, &record.event.params, &ctx)? {
        Outcome::NotYet => {
            report_line(
                json_out,
                json!({"event": "not-yet", "run_id": run_id, "kind": record.event.kind,
                       "exit": PAUSED_EXIT}),
                format!(
                    "run {run_id}: {} has not happened; still paused",
                    record.event.kind
                ),
            );
            return Err(exit_error(PAUSED_EXIT));
        }
        Outcome::Occurred(result) => result,
    };
    if record.resume.recipe.is_empty() {
        bail!("the record names no recipe to resume");
    }
    // The saved file is the run's own recipe. A step may have named another
    // one to resume (`recipe await --recipe`), which then stands.
    let report = RunReport::read(&run_dir)
        .with_context(|| format!("run {run_id} has no readable run.json"))?;
    let recipe = if record.resume.recipe == report.recipe {
        recipe_to_start(&run_dir, &run_id, &report.recipe)?
    } else {
        record.resume.recipe.clone()
    };
    let working_dir = match record.resume.working_dir.as_str() {
        "" => std::env::current_dir().context("no working directory")?,
        dir => PathBuf::from(dir),
    };
    let saved = saved_context(&run_dir, &record)?;
    let drive = is_drive(&recipe, &working_dir)?;
    let pr = super::failed_drive::pr_of_url(&record.target);
    let pause_for = record.identity();
    let await_result = super::occurred_value(&record.event.kind, result.clone(), pause_for.clone());
    let context = resume_context(&ResumeInputs {
        saved: &saved,
        autodrive_state_dir: &record.resume.autodrive_state_dir,
        result: &await_result,
        drive,
        pr: pr.as_ref(),
    });
    report_line(
        json_out,
        json!({"event": "occurred", "run_id": run_id, "kind": record.event.kind,
               "result": result, "recipe": recipe}),
        format!(
            "run {run_id}: {} happened; resuming {recipe}",
            record.event.kind
        ),
    );
    // Issue #3951: the answer is kept for the run once the new attempt has
    // started, so this step returns it in every later attempt and an earlier
    // pause is not asked again. A start that fails records nothing.
    if ANSWER.set((pause_for, await_result)).is_err() {
        bail!("a pause is already answered in this process");
    }
    start_again(run_id, &recipe, &context, &working_dir)
}

#[cfg(test)]
#[path = "resume_tests.rs"]
mod tests;
