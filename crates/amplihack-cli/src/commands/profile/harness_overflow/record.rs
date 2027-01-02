//! What overflow writes down (issue #1621): one log line per event, on the
//! step's stderr and in the run's recipe log, and one record per step in the
//! run folder, `agent-harness.jsonl`, which the run summary reads.
//!
//! Written only while the overflow list is set. Every line is static text,
//! closed-set words and harness names: no output of a harness, no login, no
//! host and no path reaches either. The record is a report, never a
//! control: nothing reads it back but the summary, and a record that
//! cannot be written changes nothing about the step.

use super::state::Return;
use super::{Harness, Reason};
use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;

/// Every line's prefix.
pub(crate) const PREFIX: &str = "amplihack.recipe.agent_harness";

/// The record file in the run folder.
pub(crate) const RECORD_FILE: &str = "agent-harness.jsonl";

/// The largest record file read back for the summary.
const MAX_RECORD_BYTES: u64 = 4 * 1024 * 1024;

/// One log line's content.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Event {
    /// The step runs again from the start on `to`, for `reason`. Written in
    /// place of the capacity wait's `waiting_for_capacity` and `start`.
    Overflow {
        from: Harness,
        to: Harness,
        reason: Reason,
    },
    /// The overflow attempt on `harness` met `why` (`usage_limit` or
    /// `login_rejected`), so the step goes on as it would have without
    /// overflow, and tries no other harness.
    Ended { harness: Harness, why: &'static str },
    /// The overflow attempt on `harness` left no final message to report:
    /// `why` is `missing`, `unreadable`, or `empty` (only for an attempt
    /// that exited 0). Such an attempt has no result, so a success becomes
    /// the step's failure rather than an empty success.
    NoFinalMessage { harness: Harness, why: &'static str },
    /// The step starts on the primary again, for `why`.
    Returned { to: Harness, why: Return },
    /// A listed harness, or overflow as a whole when `harness` is `None`,
    /// was passed over for `why`. Written once per step.
    Skipped {
        harness: Option<&'static str>,
        why: &'static str,
    },
    /// The harness the step's result came from, and when that is not the
    /// step's own, which it was and why.
    Step {
        harness: Harness,
        from: Option<(Harness, Reason)>,
    },
    /// The run's overflow state could not be read, and counts as none.
    StateUnreadable,
    /// The run's overflow state could not be written; later steps start on
    /// the primary.
    StateUnwritten,
}

/// The line for `e`.
pub(crate) fn line(e: &Event) -> String {
    let rest = match e {
        Event::Overflow { from, to, reason } => format!(
            "overflow from={} to={} reason={}",
            from.as_str(),
            to.as_str(),
            reason.as_str()
        ),
        Event::Ended { harness, why } => {
            format!("overflow_ended harness={} reason={why}", harness.as_str())
        }
        Event::NoFinalMessage { harness, why } => {
            format!("no_final_message harness={} reason={why}", harness.as_str())
        }
        Event::Returned { to, why } => {
            format!("returned to={} reason={}", to.as_str(), why.as_str())
        }
        Event::Skipped {
            harness: Some(h),
            why,
        } => format!("skipped harness={h} reason={why}"),
        Event::Skipped { harness: None, why } => format!("skipped reason={why}"),
        Event::Step {
            harness,
            from: None,
        } => format!("step harness={}", harness.as_str()),
        Event::Step {
            harness,
            from: Some((from, reason)),
        } => format!(
            "step harness={} overflow_from={} overflow_reason={}",
            harness.as_str(),
            from.as_str(),
            reason.as_str()
        ),
        Event::StateUnreadable => "state reason=unreadable".to_string(),
        Event::StateUnwritten => "state reason=unwritten".to_string(),
    };
    format!("{PREFIX} {rest}")
}

/// Writes `e` to stderr and appends it to the run's recipe log, when there
/// is one. A log that cannot be appended to changes nothing.
pub(crate) fn emit(e: &Event) {
    let line = line(e);
    crate::commands::profile::attempt::end_client_line();
    eprintln!("{line}");
    let _ = crate::commands::profile::limit_wait::append_recipe_log(
        crate::commands::profile::limit_wait::RECIPE_LOG_ENV,
        &line,
    );
}

/// One step's record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Record {
    pub(crate) v: u32,
    /// The record's position in the file, from 1.
    pub(crate) seq: u64,
    /// The harness the step's result came from.
    pub(crate) harness: String,
    /// The step's own harness, when the result came from another.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) overflow_from: Option<String>,
    /// Why, when the result came from another harness.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) overflow_reason: Option<Reason>,
}

impl Record {
    pub(crate) fn new(harness: Harness, from: Option<(Harness, Reason)>) -> Self {
        Self {
            v: 1,
            seq: 0,
            harness: harness.as_str().to_string(),
            overflow_from: from.map(|(h, _)| h.as_str().to_string()),
            overflow_reason: from.map(|(_, r)| r),
        }
    }
}

/// Appends `record` to `run_dir`'s file, numbering it. Best effort: a
/// planted symlink, a directory in the file's place or a lock held by
/// another writer skip the record rather than the step.
pub(crate) fn append(run_dir: &Path, record: &Record) {
    let mut options = OpenOptions::new();
    options.read(true).append(true).create(true);
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    let Ok(mut file) = options.open(run_dir.join(RECORD_FILE)) else {
        return;
    };
    if !file.metadata().is_ok_and(|meta| meta.is_file()) {
        return;
    }
    use fs2::FileExt;
    if FileExt::try_lock_exclusive(&file).is_err() {
        return;
    }
    let mut numbered = record.clone();
    numbered.seq = count_lines(&file) + 1;
    if let Ok(line) = serde_json::to_string(&numbered) {
        let _ = writeln!(file, "{line}");
        let _ = file.flush();
    }
    let _ = FileExt::unlock(&file);
}

/// How many lines the open file holds; zero when it cannot be read.
fn count_lines(file: &fs::File) -> u64 {
    let mut text = String::new();
    match file
        .try_clone()
        .and_then(|f| f.take(MAX_RECORD_BYTES).read_to_string(&mut text))
    {
        Ok(_) => text.lines().filter(|l| !l.trim().is_empty()).count() as u64,
        Err(_) => 0,
    }
}

/// Every record in `run_dir`, in the order written. A line that is not a
/// record, or names a harness outside the closed set, is skipped.
pub(crate) fn read_all(run_dir: &Path) -> Vec<Record> {
    let Ok(file) = fs::File::open(run_dir.join(RECORD_FILE)) else {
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
        .filter_map(|l| serde_json::from_str::<Record>(l).ok())
        .filter(|r| {
            Harness::parse(&r.harness).is_some()
                && r.overflow_from
                    .as_deref()
                    .is_none_or(|h| Harness::parse(h).is_some())
        })
        .collect()
}
