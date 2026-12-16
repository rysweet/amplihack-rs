//! What the running rotator records about itself (issue #3677).
//!
//! `rotate watch` writes `<root>/.auto-switch.d/rotate/rotator.json` when it
//! starts: its pid, the amplihack version it runs, the capabilities it has
//! and its `--margin` (issue #3765). `profile switch NAME` reads it to
//! decide whether the running rotator honours the switch hold, so the
//! warning no longer depends on which binary path the rotator runs from.
//!
//! The record has no `deny_unknown_fields`: a later release can add fields
//! or capabilities without this release reading the record as damaged.
//! Issue #3765 relies on this: the margin is kept here, not in the gate
//! record (`gate_record`), which refuses unknown fields, so an older
//! auto-switch on the same host still reads the gate and keeps overflow.
//! A rotator from a release that writes no record, or a record for another
//! pid, counts as not honouring the hold, so the warning stays.

use super::ledger::RotateState;
use super::settings::Settings;
use crate::commands::profile::ProfileError;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const VERSION: u32 = 1;
pub const FILE: &str = "rotator.json";
/// The capability of a rotator that skips its cycles while a switch holds.
pub const SWITCH_HOLD: &str = "switch_hold";
/// Issue #2339: the capability of a rotator that re-executes itself when
/// the path in [`SelfRecord::follows`] is replaced. Older readers ignore it.
pub const FOLLOWS_INSTALL: &str = "follows_install";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelfRecord {
    pub version: u32,
    /// The rotator that wrote the record.
    pub pid: u32,
    /// The amplihack version the rotator runs, for diagnosis only.
    pub amplihack: String,
    pub capabilities: Vec<String>,
    /// Issue #3765: the rotator's `--margin`, so `rotate status` counts a
    /// login as usable by the session room a swap target needs. A record
    /// from an older rotator has none; `rotate status` then takes
    /// `AMPLIHACK_ROTATE_MARGIN` or its default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub margin: Option<u8>,
    /// Issue #2339: the path the rotator re-executes when it is replaced,
    /// set with [`FOLLOWS_INSTALL`]. Removed after a failed exec.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follows: Option<PathBuf>,
    /// Issue #3867: the rotator's `--credit-fallback`, for `rotate status`
    /// and `profile usage`. None when it has none or is older.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credit_fallback: Option<String>,
    /// Issue #3157: the rotator's `--shared-live-dir`, for `rotate status`.
    /// None when the setting is off or the rotator is older.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared_live_dir: Option<String>,
}

impl SelfRecord {
    /// The record of rotator `pid` with `--margin margin`; a tracked path
    /// in `follows` adds [`FOLLOWS_INSTALL`] (issue #2339).
    pub fn new(pid: u32, margin: u8, follows: Option<&Path>) -> Self {
        let mut capabilities = vec![SWITCH_HOLD.to_string()];
        if follows.is_some() {
            capabilities.push(FOLLOWS_INSTALL.to_string());
        }
        Self {
            version: VERSION,
            pid,
            amplihack: crate::VERSION.to_string(),
            capabilities,
            margin: Some(margin),
            follows: follows.map(Path::to_path_buf),
            credit_fallback: None,
            shared_live_dir: None,
        }
    }
}

/// Writes the record for the rotator `pid`, which is this process, running
/// with `--margin margin`, and re-executing `follows` when it is replaced.
/// The daemon writes through [`write_with`].
#[cfg(test)]
pub fn write(
    rs: &RotateState,
    pid: u32,
    margin: u8,
    follows: Option<&Path>,
) -> Result<(), ProfileError> {
    store(rs, &SelfRecord::new(pid, margin, follows))
}

/// [`write`] with the rotator's `--credit-fallback` (issue #3867) and
/// `--shared-live-dir` (issue #3157), if any.
pub fn write_with(
    rs: &RotateState,
    pid: u32,
    s: &Settings,
    follows: Option<&Path>,
) -> Result<(), ProfileError> {
    let dir = s
        .shared_live
        .dir()
        .map(|d| d.to_string_lossy().into_owned());
    let r = SelfRecord {
        credit_fallback: s.credit_fallback.name().map(str::to_string),
        shared_live_dir: dir,
        ..SelfRecord::new(pid, s.margin, follows)
    };
    store(rs, &r)
}

fn store(rs: &RotateState, r: &SelfRecord) -> Result<(), ProfileError> {
    let bytes = serde_json::to_vec_pretty(r)
        .map_err(|e| ProfileError::RotateInconsistent(e.to_string()))?;
    rs.write(FILE, &bytes)
}

/// The record: `None` when missing; an error when it is not a private file,
/// does not parse or has another version.
pub fn load(rs: &RotateState) -> Result<Option<SelfRecord>, ProfileError> {
    let bad = |m: &str| ProfileError::RotateInconsistent(format!("rotator record: {m}"));
    let Some(raw) = rs.read(&rs.dir.join(FILE), "rotator record")? else {
        return Ok(None);
    };
    let r: SelfRecord = serde_json::from_slice(&raw).map_err(|_| bad("invalid JSON"))?;
    if r.version != VERSION {
        return Err(bad("unknown version"));
    }
    Ok(Some(r))
}

/// True only when the record names `pid` and lists [`SWITCH_HOLD`]. A
/// missing, damaged or foreign record is false.
pub fn honours_hold(rs: &RotateState, pid: u32) -> bool {
    matches!(load(rs), Ok(Some(r)) if r.pid == pid && r.capabilities.iter().any(|c| c == SWITCH_HOLD))
}

/// Issue #2339: true only when the record names `pid`, lists
/// [`FOLLOWS_INSTALL`] and tracks `installed`, the path `status` compares
/// with. A missing, damaged or foreign record is false.
pub fn follows_install(rs: &RotateState, pid: u32, installed: &Path) -> bool {
    matches!(load(rs), Ok(Some(r)) if r.pid == pid
        && r.capabilities.iter().any(|c| c == FOLLOWS_INSTALL)
        && r.follows.as_deref() == Some(installed))
}

/// Issue #2339: removes the follow claim from the record of `pid` after its
/// re-exec failed. A missing record, or one for another pid, is left alone.
pub fn stop_following(rs: &RotateState, pid: u32) -> Result<(), ProfileError> {
    let Some(mut r) = load(rs)? else {
        return Ok(());
    };
    if r.pid != pid {
        return Ok(());
    }
    r.capabilities.retain(|c| c != FOLLOWS_INSTALL);
    r.follows = None;
    store(rs, &r)
}
