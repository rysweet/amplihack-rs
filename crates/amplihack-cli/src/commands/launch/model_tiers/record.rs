//! Issue #1619: the measurement record — one line per launch, so the saving
//! can be counted.
//!
//! The schema is a closed set of twelve named scalars with no argv,
//! environment, prompt, working-directory or path field, pinned by
//! `tests_record.rs`: this file is a run artefact that people paste into
//! issues.
//!
//! Writing is best effort and never blocks a launch: with no run directory
//! nothing is written, and a planted symlink, a directory in the file's place
//! or a lock amplihack cannot take all skip the record rather than the step.

use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use super::table::{Effort, Tier};

/// The file every launch of one run appends to, inside `AMPLIHACK_RUN_DIR`.
pub(crate) const RECORD_FILE: &str = "model-tiers.jsonl";

/// Largest record file amplihack reads back for the run summary.
const MAX_RECORD_BYTES: u64 = 4 * 1024 * 1024;

/// Why a tier did not become a model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Fallback {
    /// The harness has no column in the mapping at all.
    NoColumn,
    /// The column exists and has no cell for this tier.
    NoMapping,
    /// The cell exists and names no model.
    NoModel,
    /// The launch goes through the LiteLLM gateway, which routes on the
    /// model name.
    Gateway,
    /// A local-model Codex launch, whose profile sets the model and the
    /// reasoning effort.
    LocalModel,
}

/// The setting that chose a launch's model in place of its tier's mapping
/// (issue #2804).
///
/// Recorded whenever one of these settings decided the model, including when
/// it happens to name the model the tier maps to, so the record says why a
/// run's launches all went to one model rather than leaving it to be guessed
/// from the environment the run inherited.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelSetBy {
    /// `model.force` in the user's own config file.
    ForceConfig,
    /// `AMPLIHACK_FORCE_MODEL`.
    ForceEnv,
    /// `AMPLIHACK_DEFAULT_MODEL`, on a launch that is not a recipe agent step.
    /// A recipe agent step does not read it.
    DefaultModelEnv,
}

impl ModelSetBy {
    /// The words the run summary adds to a launch's line. Fixed text that
    /// says which setting chose the model; never a value, a path or anything
    /// read from the environment.
    pub fn summary_text(self) -> &'static str {
        match self {
            Self::ForceConfig => "set by model.force in the user config file",
            Self::ForceEnv => "set by AMPLIHACK_FORCE_MODEL",
            Self::DefaultModelEnv => "set by AMPLIHACK_DEFAULT_MODEL",
        }
    }
}

/// One launch's tier decision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Record {
    /// Schema version of this line.
    pub(crate) v: u32,
    /// Launch sequence within the run, assigned by [`append`] under the lock.
    pub(crate) seq: u64,
    pub(crate) run_id: Option<String>,
    /// The binary amplihack launched, by name.
    pub(crate) harness: String,
    /// The mapping column that name reads.
    pub(crate) column: String,
    pub(crate) tier: Option<Tier>,
    /// The model the tier asked for.
    pub(crate) requested_model: Option<String>,
    /// The model that actually went on the command line.
    pub(crate) effective_model: Option<String>,
    pub(crate) requested_effort: Option<Effort>,
    /// The effort that actually reaches the harness: only Codex has a launch
    /// control for it.
    pub(crate) effective_effort: Option<Effort>,
    pub(crate) fallback: Option<Fallback>,
    /// The setting that chose `effective_model`, when one did rather than
    /// the tier mapping. A line written before the field existed reads back
    /// as `None`.
    #[serde(default)]
    pub(crate) model_set_by: Option<ModelSetBy>,
}

/// Append one record to `run_dir`'s file, assigning its sequence number.
///
/// Does nothing when `run_dir` is `None` or is not an existing directory;
/// amplihack never creates a run directory for this file.
pub(crate) fn append(run_dir: Option<&Path>, record: &Record) {
    // The model-tier record is a report: a skipped line is not announced and
    // the lock is never waited for.
    let _ = append_numbered(run_dir, RECORD_FILE, Duration::ZERO, |seq| {
        let mut numbered = record.clone();
        numbered.seq = seq;
        serde_json::to_string(&numbered).ok()
    });
}

/// Why [`append_numbered`] wrote no line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Skipped {
    /// No run directory was given.
    NoRunDir,
    /// The run directory given is not an existing directory.
    RunDirMissing,
    /// The file could not be opened (a planted symlink lands here too).
    Open(String),
    /// Something other than a regular file is in the file's place.
    NotAFile,
    /// Another writer still held the lock when the wait ran out.
    Locked,
    /// The line could not be built.
    Serialize,
    /// The write itself failed.
    Write(String),
}

impl std::fmt::Display for Skipped {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoRunDir => write!(f, "no run directory is set"),
            Self::RunDirMissing => write!(f, "the run directory does not exist"),
            Self::Open(error) => write!(f, "the file could not be opened: {error}"),
            Self::NotAFile => write!(f, "the path is not a regular file"),
            Self::Locked => write!(f, "another writer held the file's lock"),
            Self::Serialize => write!(f, "the line could not be serialised"),
            Self::Write(error) => write!(f, "the write failed: {error}"),
        }
    }
}

/// Append the line `line` builds for its sequence number to `file_name` in
/// `run_dir`, under the rules [`append`] states: nothing without an existing
/// run directory, no symlink followed and a mode of 0600. The lock is
/// retried for up to `lock_wait` (zero tries once). Shared with the agent
/// usage record (issue #3819), which waits for the lock and reports the
/// [`Skipped`] reason; the model-tier record does neither.
pub(crate) fn append_numbered(
    run_dir: Option<&Path>,
    file_name: &str,
    lock_wait: Duration,
    line: impl FnOnce(u64) -> Option<String>,
) -> Result<(), Skipped> {
    let dir = run_dir.ok_or(Skipped::NoRunDir)?;
    if !fs::metadata(dir).is_ok_and(|meta| meta.is_dir()) {
        return Err(Skipped::RunDirMissing);
    }
    let path = dir.join(file_name);
    let mut options = OpenOptions::new();
    options.read(true).append(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // O_NOFOLLOW refuses a planted symlink rather than following it into,
        // say, a settings file. A directory in the file's place fails too.
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    let mut file = options
        .open(&path)
        .map_err(|error| Skipped::Open(error.kind().to_string()))?;
    // The open handle, not the path: re-stating by path would check a
    // different object from the one about to be written.
    if !file.metadata().is_ok_and(|meta| meta.is_file()) {
        return Err(Skipped::NotAFile);
    }
    // Advisory. The wait is bounded so a record never holds up the launch
    // it describes for longer than `lock_wait`.
    use fs2::FileExt;
    let deadline = Instant::now() + lock_wait;
    while FileExt::try_lock_exclusive(&file).is_err() {
        if Instant::now() >= deadline {
            return Err(Skipped::Locked);
        }
        std::thread::sleep(LOCK_RETRY);
    }
    let seq = count_lines(&mut file) + 1;
    let written = match line(seq) {
        Some(line) => writeln!(file, "{line}")
            .and_then(|()| file.flush())
            .map_err(|error| Skipped::Write(error.kind().to_string())),
        None => Err(Skipped::Serialize),
    };
    let _ = FileExt::unlock(&file);
    written
}

/// How often a waiting writer retries the lock.
const LOCK_RETRY: Duration = Duration::from_millis(20);

/// How many records the open file already holds, counting a line that is not
/// a valid record: the sequence numbers launches, not valid records.
///
/// Zero when the file is not valid UTF-8, and short of the truth past the
/// `MAX_RECORD_BYTES` cut, so `seq` can repeat. The record is a report, not a
/// control.
fn count_lines(file: &mut fs::File) -> u64 {
    let mut text = String::new();
    if file
        .try_clone()
        .and_then(|handle| handle.take(MAX_RECORD_BYTES).read_to_string(&mut text))
        .is_err()
    {
        return 0;
    }
    text.lines().filter(|line| !line.trim().is_empty()).count() as u64
}

/// Every record of the run in `run_dir`, in launch order.
///
/// A half-written or unreadable line is skipped: the run summary is a report
/// and must never fail because of what it reports on.
pub(crate) fn read_all(run_dir: &Path) -> Vec<Record> {
    let path = run_dir.join(RECORD_FILE);
    let Ok(file) = fs::File::open(&path) else {
        return Vec::new();
    };
    let mut text = String::new();
    if file
        .take(MAX_RECORD_BYTES)
        .read_to_string(&mut text)
        .is_err()
    {
        return Vec::new();
    }
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .filter_map(|line| serde_json::from_str::<Record>(line).ok())
        .collect()
}
