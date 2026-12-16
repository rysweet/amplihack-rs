//! Issue #3931: the pause record, `<run folder>/await.json`, and the saved
//! context beside it, `<run folder>/await-context.json`.
//!
//! Both are written atomically with mode 0600 and never through a symlink.
//! A record is read only when it is a regular file owned by this user, not
//! writable or readable by anyone else, at most [`MAX_RECORD_BYTES`], of
//! [`VERSION`], with kind `paused` and a valid run id. Anything else is
//! refused with a reason, never trusted.

use std::io::ErrorKind;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::commands::cleanup::run_dir::{read_capped_nofollow_with_metadata, write_atomic_0600};
use crate::commands::recipe::run_id::validate_run_id;

/// The record file in a run folder.
pub(crate) const AWAIT_FILE: &str = "await.json";
/// The saved recipe context in a run folder.
pub(crate) const AWAIT_CONTEXT_FILE: &str = "await-context.json";
/// The record format this binary writes and accepts.
pub(crate) const VERSION: u32 = 1;
/// The largest record read, in bytes.
pub(crate) const MAX_RECORD_BYTES: u64 = 64 * 1024;
/// The largest saved context read, in bytes.
pub(crate) const MAX_CONTEXT_BYTES: u64 = 1024 * 1024;
/// The operator inputs of a run, saved by `recipe run` in its run folder so
/// a step that pauses can hand them to `recipe await --context-file`.
pub(crate) const RESUME_CONTEXT_FILE: &str = "resume-context.json";
/// The path of the recipe file a run was started from, saved beside
/// [`RESUME_CONTEXT_FILE`] so `recipe resume` starts the run from the same
/// file. Absent when the run was started by name (issue #3951).
pub(crate) const RESUME_RECIPE_FILE: &str = "resume-recipe";
/// The record's `kind`.
pub(crate) const KIND_PAUSED: &str = "paused";

/// The event a paused run waits for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EventSpec {
    pub kind: String,
    pub params: Value,
}

/// What `recipe resume` needs to start the same run again.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Resume {
    /// The recipe the top-level `recipe run` ran, as it was given.
    pub recipe: String,
    /// Always [`AWAIT_CONTEXT_FILE`], inside the run folder.
    pub context_file: String,
    /// The working directory of that `recipe run`.
    pub working_dir: String,
    /// The drive's state folder, empty for other recipes.
    pub autodrive_state_dir: String,
    /// The newest guidance entry when the run paused, or empty.
    pub guidance_mark: String,
}

/// The pause record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AwaitRecord {
    pub version: u32,
    pub kind: String,
    pub run_id: String,
    pub recipe: String,
    /// The step that resumes the work.
    pub step: String,
    pub event: EventSpec,
    pub resume: Resume,
    /// The pull request URL, or empty.
    pub target: String,
    pub owner: String,
    pub question: String,
    /// For display only. Nothing compares it with the clock to decide.
    pub paused_at: String,
    /// Issue #3951: the identity of this pause ([`pause_identity`]). A record written before it existed has none;
    /// [`AwaitRecord::identity`] derives it then.
    #[serde(default, rename = "for", skip_serializing_if = "Value::is_null")]
    pub pause_for: Value,
}

/// Issue #3951: what tells one await-answer step from another in a run. With
/// a `--step` it is the event kind and that step alone, because a resumed run
/// may compute other parameters. Without one it is the kind and the event
/// params as the step gave them, before an answer mark is added. The
/// `question`, `owner` and `target` text is never part of it: an earlier step
/// may word it differently in each attempt.
pub(crate) fn pause_identity(kind: &str, step: &str, params: &Value) -> Value {
    if !step.is_empty() {
        return serde_json::json!({"kind": kind, "step": step});
    }
    let mut params = params.clone();
    if let Some(map) = params.as_object_mut() {
        for text in ["question", "owner", "target"] {
            map.remove(text);
        }
    }
    serde_json::json!({"kind": kind, "params": params})
}

impl AwaitRecord {
    /// The identity of this pause: the stored one, or for an older record
    /// one derived from its event and step.
    pub(crate) fn identity(&self) -> Value {
        if self.pause_for.is_object() {
            return self.pause_for.clone();
        }
        pause_identity(&self.event.kind, &self.step, &self.event.params)
    }
}

/// Why a record was refused.
#[derive(Debug, thiserror::Error)]
pub(crate) enum RecordError {
    #[error("{0}: no pause record")]
    Missing(PathBuf),
    #[error("{0}: refused: {1}")]
    Refused(PathBuf, &'static str),
    #[error("{0}: cannot read: {1}")]
    Io(PathBuf, std::io::Error),
}

/// The effective user id of this process.
pub(crate) fn current_euid() -> u32 {
    // SAFETY: geteuid has no preconditions and cannot fail.
    unsafe { libc::geteuid() }
}

/// Writes `record` to `<run_dir>/await.json`.
pub(crate) fn write_record(run_dir: &Path, record: &AwaitRecord) -> Result<PathBuf> {
    if !validate_run_id(&record.run_id) {
        bail!("invalid recipe run id {:?}", record.run_id);
    }
    check_run_dir(run_dir)?;
    let mut bytes = serde_json::to_vec_pretty(record).context("cannot encode the pause record")?;
    bytes.push(b'\n');
    if bytes.len() as u64 > MAX_RECORD_BYTES {
        bail!("the pause record is larger than {MAX_RECORD_BYTES} bytes");
    }
    let path = run_dir.join(AWAIT_FILE);
    write_atomic_0600(&path, &bytes)?;
    Ok(path)
}

/// The run folder must be a real folder of this user.
pub(crate) fn check_run_dir(run_dir: &Path) -> Result<()> {
    let meta = std::fs::symlink_metadata(run_dir)
        .with_context(|| format!("cannot check run folder {}", run_dir.display()))?;
    if !meta.file_type().is_dir() {
        bail!(
            "refusing run folder {}: not a real folder",
            run_dir.display()
        );
    }
    if meta.uid() != current_euid() {
        bail!(
            "refusing run folder {}: owned by another user",
            run_dir.display()
        );
    }
    Ok(())
}

/// Reads and checks a pause record at `path`.
pub(crate) fn read_record(path: &Path) -> Result<AwaitRecord, RecordError> {
    let refused = |why| RecordError::Refused(path.to_path_buf(), why);
    let (bytes, meta) = match read_capped_nofollow_with_metadata(path, MAX_RECORD_BYTES) {
        Ok(read) => read,
        Err(e) if e.kind() == ErrorKind::NotFound => {
            return Err(RecordError::Missing(path.to_path_buf()));
        }
        Err(e) if e.raw_os_error() == Some(libc::ELOOP) => return Err(refused("a symlink")),
        Err(e) if e.kind() == ErrorKind::InvalidInput => return Err(refused("not a regular file")),
        Err(e) if e.kind() == ErrorKind::InvalidData => return Err(refused("too large")),
        Err(e) => return Err(RecordError::Io(path.to_path_buf(), e)),
    };
    if meta.uid() != current_euid() {
        return Err(refused("owned by another user"));
    }
    if meta.mode() & 0o077 != 0 {
        return Err(refused("readable or writable by others"));
    }
    let record: AwaitRecord =
        serde_json::from_slice(&bytes).map_err(|_| refused("not a pause record"))?;
    if record.version != VERSION {
        return Err(refused("another record version"));
    }
    if record.kind != KIND_PAUSED {
        return Err(refused("not a paused record"));
    }
    if !validate_run_id(&record.run_id) {
        return Err(refused("an invalid run id"));
    }
    if !record.resume.context_file.is_empty() && record.resume.context_file != AWAIT_CONTEXT_FILE {
        return Err(refused("a context file outside the run folder"));
    }
    if !record.event.params.is_object() {
        return Err(refused("event params that are not a JSON object"));
    }
    Ok(record)
}

/// Whether a context key names a secret, which is never saved.
pub(crate) fn is_secret_key(key: &str) -> bool {
    let upper = key.to_ascii_uppercase();
    [
        "TOKEN",
        "SECRET",
        "PASSWORD",
        "PASSWD",
        "CREDENTIAL",
        "API_KEY",
        "PRIVATE_KEY",
    ]
    .iter()
    .any(|word| upper.contains(word))
}

/// Writes the context to `<run_dir>/await-context.json`, without any key
/// that names a secret. Values are kept as they are.
pub(crate) fn write_context(run_dir: &Path, context: &Map<String, Value>) -> Result<PathBuf> {
    check_run_dir(run_dir)?;
    let kept: Map<String, Value> = context
        .iter()
        .filter(|(key, _)| !is_secret_key(key))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    let bytes = serde_json::to_vec(&kept).context("cannot encode the saved context")?;
    if bytes.len() as u64 > MAX_CONTEXT_BYTES {
        bail!("the saved context is larger than {MAX_CONTEXT_BYTES} bytes");
    }
    let path = run_dir.join(AWAIT_CONTEXT_FILE);
    write_atomic_0600(&path, &bytes)?;
    Ok(path)
}

/// Writes the operator inputs of a run to `<run_dir>/resume-context.json`
/// (0600, atomic), without any key that names a secret. A context larger
/// than [`MAX_CONTEXT_BYTES`] is not saved, and the run cannot pause then.
/// `recipe_file` goes to `resume-recipe`. Without one, a `resume-recipe` that
/// an earlier attempt left is removed: this attempt runs the recipe by name.
pub(crate) fn write_resume_context(
    run_dir: &Path,
    inputs: &std::collections::BTreeMap<String, String>,
    recipe_file: Option<&Path>,
) -> Result<()> {
    check_run_dir(run_dir)?;
    let kept: Map<String, Value> = inputs
        .iter()
        .filter(|(key, _)| !is_secret_key(key))
        .map(|(key, value)| (key.clone(), Value::String(value.clone())))
        .collect();
    let bytes = serde_json::to_vec(&kept).context("cannot encode the run's inputs")?;
    if bytes.len() as u64 > MAX_CONTEXT_BYTES {
        bail!("the run's inputs are larger than {MAX_CONTEXT_BYTES} bytes");
    }
    // The recipe first: once resume-context.json is there the run can be
    // resumed, and it must start from the right recipe.
    let saved = run_dir.join(RESUME_RECIPE_FILE);
    match recipe_file {
        Some(file) => write_atomic_0600(&saved, file.as_os_str().as_encoded_bytes())?,
        None => match std::fs::remove_file(&saved) {
            Err(e) if e.kind() != ErrorKind::NotFound => {
                return Err(e).with_context(|| format!("cannot remove {}", saved.display()));
            }
            _ => {}
        },
    }
    write_atomic_0600(&run_dir.join(RESUME_CONTEXT_FILE), &bytes)
}

/// The recipe path saved in `<run_dir>/resume-recipe`, read with the checks
/// of a pause record, or `None` when there is none.
pub(crate) fn read_resume_recipe(run_dir: &Path) -> Result<Option<PathBuf>> {
    let path = run_dir.join(RESUME_RECIPE_FILE);
    let (bytes, meta) = match read_capped_nofollow_with_metadata(&path, 4096) {
        Ok(read) => read,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).with_context(|| format!("refusing {}", path.display())),
    };
    if meta.uid() != current_euid() || meta.mode() & 0o077 != 0 {
        bail!(
            "refusing {}: not a private file of this user",
            path.display()
        );
    }
    let recipe = PathBuf::from(std::ffi::OsString::from(
        String::from_utf8(bytes).context("the saved recipe path is not UTF-8")?,
    ));
    if !recipe.is_absolute() {
        bail!("refusing {}: not an absolute path", path.display());
    }
    Ok(Some(recipe))
}

/// Removes `<run_dir>/resume-context.json`, `resume-recipe` and the
/// answered-pause record (issue #3951), when they are there.
pub(crate) fn remove_resume_context(run_dir: &Path) {
    for name in [
        RESUME_CONTEXT_FILE,
        RESUME_RECIPE_FILE,
        super::answered::ANSWERED_FILE,
    ] {
        if let Err(error) = std::fs::remove_file(run_dir.join(name))
            && error.kind() != ErrorKind::NotFound
        {
            eprintln!(
                "{}",
                crate::run_guidance::sanitize::sanitize_line(&format!(
                    "amplihack: cannot remove {name}: {error}"
                ))
            );
        }
    }
}
