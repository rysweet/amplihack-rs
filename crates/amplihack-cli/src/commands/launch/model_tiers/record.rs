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
    append_numbered(run_dir, RECORD_FILE, |seq| {
        let mut numbered = record.clone();
        numbered.seq = seq;
        serde_json::to_string(&numbered).ok()
    });
}

/// Append the line `line` builds for its sequence number to `file_name` in
/// `run_dir`, under the rules [`append`] states: nothing without an existing
/// run directory, no symlink followed, a mode of 0600, and a lock that is
/// skipped rather than waited for. Shared with the agent usage record (issue
/// #3819).
pub(crate) fn append_numbered(
    run_dir: Option<&Path>,
    file_name: &str,
    line: impl FnOnce(u64) -> Option<String>,
) {
    let Some(dir) = run_dir else { return };
    if !fs::metadata(dir).is_ok_and(|meta| meta.is_dir()) {
        return;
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
    let Ok(mut file) = options.open(&path) else {
        return;
    };
    // The open handle, not the path: re-stating by path would check a
    // different object from the one about to be written.
    if !file.metadata().is_ok_and(|meta| meta.is_file()) {
        return;
    }
    // Advisory, and skipping beats blocking: the record is a report, and it
    // must never hold up the launch it describes.
    use fs2::FileExt;
    if FileExt::try_lock_exclusive(&file).is_err() {
        return;
    }
    let seq = count_lines(&mut file) + 1;
    if let Some(line) = line(seq) {
        let _ = writeln!(file, "{line}");
        let _ = file.flush();
    }
    let _ = FileExt::unlock(&file);
}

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
