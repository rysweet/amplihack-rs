//! What the running rotator records about itself (issue #3677).
//!
//! `rotate watch` writes `<root>/.auto-switch.d/rotate/rotator.json` when it
//! starts: its pid, the amplihack version it runs and the capabilities it
//! has. `profile switch NAME` reads it to decide whether the running rotator
//! honours the switch hold, so the warning no longer depends on which binary
//! path the rotator runs from.
//!
//! The record has no `deny_unknown_fields`: a later release can add fields
//! or capabilities without this release reading the record as damaged.
//! A rotator from a release that writes no record, or a record for another
//! pid, counts as not honouring the hold, so the warning stays.

use super::ledger::RotateState;
use crate::commands::profile::ProfileError;
use serde::{Deserialize, Serialize};

const VERSION: u32 = 1;
pub const FILE: &str = "rotator.json";
/// The capability of a rotator that skips its cycles while a switch holds.
pub const SWITCH_HOLD: &str = "switch_hold";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelfRecord {
    pub version: u32,
    /// The rotator that wrote the record.
    pub pid: u32,
    /// The amplihack version the rotator runs, for diagnosis only.
    pub amplihack: String,
    pub capabilities: Vec<String>,
}

impl SelfRecord {
    pub fn new(pid: u32) -> Self {
        Self {
            version: VERSION,
            pid,
            amplihack: crate::VERSION.to_string(),
            capabilities: vec![SWITCH_HOLD.to_string()],
        }
    }
}

/// Writes the record for the rotator `pid`, which is this process.
pub fn write(rs: &RotateState, pid: u32) -> Result<(), ProfileError> {
    let bytes = serde_json::to_vec_pretty(&SelfRecord::new(pid))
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
