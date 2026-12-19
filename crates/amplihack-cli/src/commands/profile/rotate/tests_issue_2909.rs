//! Issue #2909: the watch loop runs a cycle when the ledger says something
//! the last cycle did not act on. Issue #3997: no limit on a whole login is
//! in the ledger any more (it is a hand-off, which the watch reads
//! directly), so what is left here is the rule for a ledger that cannot be
//! loaded. Pure functions and a temporary ledger; no sleeps, no daemon.

use super::super::daemon::wake::{Records, moved};
use super::super::ledger::{RotateLedger, RotateState};
use std::fs;
use std::os::unix::fs::PermissionsExt;

const NOW: i64 = 1_793_389_376;

fn root() -> (tempfile::TempDir, RotateState) {
    let tmp = tempfile::tempdir().unwrap();
    fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let rs = RotateState::new(tmp.path());
    rs.ensure().unwrap();
    (tmp, rs)
}

/// The ledger as the watch loop reads it: `None` when it cannot be loaded,
/// an empty ledger when it is missing.
fn as_read(rs: &RotateState) -> Option<RotateLedger> {
    rs.load_ledger().ok().map(Option::unwrap_or_default)
}

#[test]
fn an_unloadable_ledger_runs_a_cycle_and_a_missing_one_reads_as_empty() {
    let empty = Records::of(&RotateLedger::default());
    let (_t, rs) = root();
    let missing = as_read(&rs);
    assert_eq!(missing.as_ref(), Some(&RotateLedger::default()));
    assert!(!moved(&empty, missing.as_ref(), NOW), "nothing changed");
    // An API-key `live_kind` with no live login is refused on load.
    let bad = serde_json::json!({"version": 1, "live_kind": "platform"});
    fs::write(&rs.ledger, bad.to_string()).unwrap();
    fs::set_permissions(&rs.ledger, fs::Permissions::from_mode(0o600)).unwrap();
    let unloadable = as_read(&rs);
    assert!(unloadable.is_none(), "this ledger cannot be loaded");
    assert!(
        moved(&empty, unloadable.as_ref(), NOW),
        "the cycle reports why"
    );
}
