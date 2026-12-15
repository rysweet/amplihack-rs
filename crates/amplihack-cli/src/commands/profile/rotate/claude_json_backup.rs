//! Issue #3884: one backup a day of `~/.claude.json`.
//! Stub for the tests; the behaviour follows.
// The stubs do nothing until the next commit.
#![allow(dead_code)]

use super::super::super::ledger::RotateState;
use std::io;

/// The folder under the rotate state that holds the backups.
pub const DIR: &str = "claude-json-backups";

/// Keeps `bytes` as the backup for the UTC day of `at`.
pub fn keep(_rs: &RotateState, _bytes: &[u8], _at: i64) -> io::Result<()> {
    Ok(())
}
