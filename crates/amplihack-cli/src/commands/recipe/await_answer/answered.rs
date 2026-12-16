//! Issue #3951: the answered-pause record, `<run folder>/answered.json`.
//!
//! A run with two await-answer steps pauses twice. When `recipe resume`
//! finds the event of a pause and the new attempt has started, `{for, value}`
//! is appended here ([`append`]): `for` is the pause identity
//! ([`super::record::pause_identity`]) and `value` the `await_result` the
//! resumed run is given. An answer already recorded is not appended again. In every later attempt of the
//! run, a step called with `--answered` takes the entry for its own
//! identity ([`take`]), so an earlier step returns its recorded answer and
//! does not pause again. An entry is used at most once per attempt
//! (`AMPLIHACK_RECIPE_RUN_ID`), so one answer is counted once, even for two
//! identical pauses.
//!
//! The file is written atomically with mode 0600, never through a symlink,
//! and read with the checks of a pause record, capped like the saved
//! context. `recipe run` removes it when the run ends other than paused.

use std::io::ErrorKind;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::record::{MAX_CONTEXT_BYTES, check_run_dir, current_euid};
use crate::commands::cleanup::run_dir::{read_capped_nofollow_with_metadata, write_atomic_0600};

/// The answered-pause record in a run folder.
pub(crate) const ANSWERED_FILE: &str = "answered.json";

/// One answered pause.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Entry {
    /// The pause identity.
    #[serde(rename = "for")]
    pub pause_for: Value,
    /// The `await_result` of that pause.
    pub value: Value,
    /// The attempt (correlation id) that last used the entry, or empty.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub used_in: String,
}

/// The entries of `<run_dir>/answered.json`, or none when there is no file.
/// A file that is a link, not this user's, readable or writable by others,
/// too large or not a list of entries is refused.
pub(crate) fn read(run_dir: &Path) -> Result<Vec<Entry>> {
    let path = run_dir.join(ANSWERED_FILE);
    let (bytes, meta) = match read_capped_nofollow_with_metadata(&path, MAX_CONTEXT_BYTES) {
        Ok(read) => read,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e).with_context(|| format!("refusing {}", path.display())),
    };
    if meta.uid() != current_euid() || meta.mode() & 0o077 != 0 {
        bail!(
            "refusing {}: not a private file of this user",
            path.display()
        );
    }
    serde_json::from_slice(&bytes)
        .with_context(|| format!("refusing {}: not an answered-pause record", path.display()))
}

fn write(run_dir: &Path, entries: &[Entry]) -> Result<()> {
    check_run_dir(run_dir)?;
    let mut bytes = serde_json::to_vec_pretty(entries).context("cannot encode answered.json")?;
    bytes.push(b'\n');
    if bytes.len() as u64 > MAX_CONTEXT_BYTES {
        bail!("{ANSWERED_FILE} would be larger than {MAX_CONTEXT_BYTES} bytes");
    }
    write_atomic_0600(&run_dir.join(ANSWERED_FILE), &bytes)
}

/// Appends the answer of the pause `pause_for`, unless the same answer of
/// the same pause is recorded already.
pub(crate) fn append(run_dir: &Path, pause_for: &Value, value: &Value) -> Result<()> {
    let mut entries = read(run_dir)?;
    if entries
        .iter()
        .any(|entry| entry.pause_for == *pause_for && entry.value == *value)
    {
        return Ok(());
    }
    entries.push(Entry {
        pause_for: pause_for.clone(),
        value: value.clone(),
        used_in: String::new(),
    });
    write(run_dir, &entries)
}

/// What [`take`] found for a pause.
#[derive(Debug, PartialEq)]
pub(crate) enum Taken {
    /// An entry not yet used in this attempt, now marked used.
    Value(Value),
    /// Entries for this pause exist, all used in this attempt already.
    Spent,
    /// No entry names this pause.
    None,
}

/// The first entry for `pause_for` not yet used in `attempt`, marked used
/// by it. An empty `attempt` finds nothing.
pub(crate) fn take(run_dir: &Path, pause_for: &Value, attempt: &str) -> Result<Taken> {
    if attempt.is_empty() {
        return Ok(Taken::None);
    }
    let mut entries = read(run_dir)?;
    let mut named = false;
    for entry in entries.iter_mut() {
        if entry.pause_for != *pause_for {
            continue;
        }
        named = true;
        if entry.used_in != attempt {
            entry.used_in = attempt.to_string();
            let value = entry.value.clone();
            write(run_dir, &entries)?;
            return Ok(Taken::Value(value));
        }
    }
    Ok(if named { Taken::Spent } else { Taken::None })
}

#[cfg(test)]
#[path = "answered_tests.rs"]
mod tests;
