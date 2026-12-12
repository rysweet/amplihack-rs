//! Issue #3768: which models a step on this host is waiting on.
//!
//! While a supervised step waits after a limit that named one model, on any
//! login, it holds a marker file in
//! `<root>/.auto-switch.d/rotate/model_waits/`, named `<pid>-<unique>` and
//! holding `{pid, model}` ([`hold`]). It writes the file without the rotate
//! lock and privately, and removes it when the wait ends ([`Waiting`] is
//! dropped). The cycle reads the markers ([`waited`]): it counts a marker
//! only while its process is running, and removes one it cannot parse or
//! whose process has ended. It looks only at names of the marker's own form
//! ([`is_marker_name`]), so the temporary file a step is still writing
//! (`.<name>.tmp.<pid>.<nanos>`, renamed into place by
//! `write_private_atomic`) is neither counted nor removed. Nothing is
//! watched or scheduled; the markers are read when a cycle is about to move
//! onto a credit login (`model_avoid`).

use super::super::ledger::{RotateState, trusted};
use crate::commands::profile::auto_switch::kit::{
    ensure_private_dir, read_bounded_nofollow, write_private_atomic,
};
use amplihack_utils::limit_model::LimitModel;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// The folder of the markers, under the rotate state folder.
pub(in crate::commands::profile) const DIR: &str = "model_waits";
/// The most markers one read looks at, and the largest marker read.
const MAX_MARKERS: usize = 256;
const MAX_MARKER_BYTES: u64 = 256;

static SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Marker {
    pid: u32,
    model: String,
}

/// A step's marker; the file is removed when this is dropped.
#[derive(Debug)]
pub(in crate::commands::profile) struct Waiting {
    path: PathBuf,
}

impl Drop for Waiting {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn dir(rs: &RotateState) -> PathBuf {
    rs.dir.join(DIR)
}

/// Whether `name` has the form of a marker, `<pid>-<nanos>-<seq>` with every
/// part decimal digits. Anything else in the folder, such as a step's
/// temporary file, is not a marker.
fn is_marker_name(name: &str) -> bool {
    let mut parts = 0;
    for part in name.split('-') {
        if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
        parts += 1;
    }
    parts == 3
}

/// Writes this process's marker for a wait on `model` under the ledger root
/// of `rs`. On an error the wait goes on without a marker, so the rotator is
/// not told of it; the caller reports the error, which names the cause.
pub(in crate::commands::profile) fn hold(
    rs: &RotateState,
    model: LimitModel,
) -> Result<Waiting, String> {
    rs.ensure()
        .map_err(|e| format!("the rotate state folder: {e}"))?;
    let dir = dir(rs);
    ensure_private_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let name = format!("{pid}-{nanos}-{}", SEQ.fetch_add(1, Ordering::Relaxed));
    let marker = Marker {
        pid,
        model: model.noun().to_string(),
    };
    let bytes = serde_json::to_vec(&marker).map_err(|e| format!("serialising the marker: {e}"))?;
    let path = dir.join(&name);
    write_private_atomic(&dir, &name, &bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(Waiting { path })
}

/// Whether process `pid` is running. A process of another user counts.
fn running(pid: u32) -> bool {
    let Ok(pid) = i32::try_from(pid) else {
        return false;
    };
    if pid < 1 {
        return false;
    }
    // SAFETY: signal 0 only checks that `pid` exists; `pid` is positive, so
    // this never addresses a process group or every process.
    if unsafe { libc::kill(pid, 0) } == 0 {
        return true;
    }
    std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
}

/// What one marker file says, `None` when it cannot be parsed.
fn read(path: &Path) -> Result<Option<(u32, LimitModel)>, ()> {
    let Ok(Some((raw, meta))) = read_bounded_nofollow(path, MAX_MARKER_BYTES) else {
        return Ok(None);
    };
    if !trusted(&meta) {
        return Err(()); // Someone else's file: neither counted nor removed.
    }
    let Ok(m) = serde_json::from_slice::<Marker>(&raw) else {
        return Ok(None);
    };
    Ok(LimitModel::parse(&m.model).map(|model| (m.pid, model)))
}

/// The models a running step on this host is waiting on, from the markers
/// under the ledger root of `rs`. A marker that cannot be parsed, or whose
/// process has ended, is removed. An entry whose name is not of the
/// marker's form is left alone and does not count towards `MAX_MARKERS`.
pub(in crate::commands::profile) fn waited(rs: &RotateState) -> BTreeSet<LimitModel> {
    let mut models = BTreeSet::new();
    let Ok(entries) = std::fs::read_dir(dir(rs)) else {
        return models;
    };
    let markers = entries
        .flatten()
        .filter(|e| e.file_name().to_str().is_some_and(is_marker_name))
        .take(MAX_MARKERS);
    for entry in markers {
        let path = entry.path();
        match read(&path) {
            Ok(Some((pid, model))) if running(pid) => {
                models.insert(model);
            }
            Ok(_) => {
                let _ = std::fs::remove_file(&path);
            }
            Err(()) => {}
        }
    }
    models
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_names_of_the_marker_form_are_markers() {
        assert!(is_marker_name("12-345-0"));
        for name in [
            ".12-345-0.tmp.12.999",
            "12-345",
            "12-345-0-1",
            "12--0",
            "a-1-2",
            "12-345-0.tmp",
            "",
        ] {
            assert!(!is_marker_name(name), "{name:?}");
        }
    }

    #[test]
    fn a_temporary_file_being_written_is_neither_counted_nor_removed() {
        let tmp = tempfile::tempdir().unwrap();
        let rs = RotateState::new(tmp.path());
        let _waiting = hold(&rs, LimitModel::Fable).expect("marker written");
        let folder = dir(&rs);
        let pid = std::process::id();
        let empty = folder.join(format!(".{pid}-1-0.tmp.{pid}.1"));
        std::fs::write(&empty, b"").unwrap();
        let partial = folder.join(format!(".{pid}-2-0.tmp.{pid}.2"));
        std::fs::write(&partial, b"{\"pid\":").unwrap();
        assert_eq!(waited(&rs), BTreeSet::from([LimitModel::Fable]));
        assert!(empty.exists(), "an empty temporary file is left alone");
        assert!(partial.exists(), "a partial temporary file is left alone");
    }

    #[test]
    fn a_marker_that_cannot_be_written_is_an_error_naming_the_cause() {
        let tmp = tempfile::tempdir().unwrap();
        let rs = RotateState::new(tmp.path());
        rs.ensure().unwrap();
        let folder = dir(&rs);
        std::fs::write(&folder, b"").unwrap();
        let why = hold(&rs, LimitModel::Fable).expect_err("no marker can be written");
        assert!(why.contains(&folder.display().to_string()), "{why}");
    }
}
