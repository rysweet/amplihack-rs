//! Issue #3627: which readings of the block on a credit login end that
//! login's spend-limit wait (`CreditBlock`), and when a step under an
//! inherited profile may take that wait (`rotator_lifts`). Only a block read
//! standing that then no longer stands ends the wait: before its own
//! `until` it was lifted, at or after it it ended by the rotator's rule. The
//! readings are written by the test, as the rotate ledger would hold them,
//! and the later cases read a real ledger in a private temporary profile
//! root. A real rotate cycle drives the same reading in
//! `rotate/tests_issue_3627_cycle.rs`.

use super::{CreditBlock, rotator_lifts};
use crate::commands::profile::limit_wait::wait::BlockEnd;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::ledger::{OverflowBlock, RotateLedger, RotateState};
use std::path::{Path, PathBuf};

const NOW: i64 = 1_800_000_000;
const DAY: i64 = 86_400;

fn login() -> ProfileName {
    ProfileName::parse("team-credits").unwrap()
}

fn watch() -> CreditBlock {
    CreditBlock::new(PathBuf::from("/nonexistent"), login())
}

/// A step's spend block written at `at`, due to end at `until`.
fn spend(at: i64, until: i64) -> OverflowBlock {
    let mut b = OverflowBlock::spend_limit_until(at, until);
    b.kind = Some("spend_limit".into());
    b
}

#[test]
fn a_block_lifted_before_its_end_ends_the_wait() {
    let mut w = watch();
    let b = spend(NOW - 60, NOW + 2 * DAY);
    assert_eq!(w.read(Some(&b), NOW), None, "the baseline");
    assert_eq!(w.read(Some(&b), NOW + 300), None, "still standing");
    // The rotator's accepted call ends it, and the save prunes it.
    assert_eq!(w.read(None, NOW + 600), Some(BlockEnd::Lifted));
}

#[test]
fn a_block_ended_in_place_before_its_end_ends_the_wait() {
    let mut w = watch();
    assert_eq!(w.read(Some(&spend(NOW - 60, NOW + 2 * DAY)), NOW), None);
    // Lifted to the accepted call's time and not yet pruned.
    let ended = spend(NOW - 60, NOW + 500);
    assert_eq!(w.read(Some(&ended), NOW + 600), Some(BlockEnd::Lifted));
}

#[test]
fn a_block_that_reaches_its_own_end_ends_the_wait() {
    // The rotator's save at or after the block's end drops it, or keeps it
    // past its end until the save prunes it: either way it no longer stands
    // by the rotator's rule, and the wait does not outlive it.
    for (label, block) in [
        ("pruned", None),
        ("kept past its end", Some(spend(NOW - 60, NOW + 2 * DAY))),
    ] {
        let mut w = watch();
        let b = spend(NOW - 60, NOW + 2 * DAY);
        assert_eq!(w.read(Some(&b), NOW), None, "{label}: the baseline");
        let got = w.read(block.as_ref(), NOW + 2 * DAY);
        assert_eq!(got, Some(BlockEnd::Ended), "{label}");
    }
}

#[test]
fn no_block_read_standing_ends_nothing() {
    let mut w = watch();
    assert_eq!(w.read(None, NOW), None);
    assert_eq!(w.read(None, NOW + 600), None);
    let old = spend(NOW - 2 * DAY, NOW - DAY);
    assert_eq!(w.read(Some(&old), NOW + 900), None, "one already ended");
}

#[test]
fn a_newer_block_becomes_the_baseline() {
    let mut w = watch();
    assert_eq!(w.read(Some(&spend(NOW - 60, NOW + 2 * DAY)), NOW), None);
    // The login declined again: a later spend limit wrote a new block.
    let newer = spend(NOW + 500, NOW + 500 + DAY);
    assert_eq!(w.read(Some(&newer), NOW + 600), None);
    // That block is lifted: the wait ends.
    assert_eq!(w.read(None, NOW + 900), Some(BlockEnd::Lifted));
}

/// A private profile root holding a rotate ledger with `blocks`.
fn root_with(blocks: &[(&str, OverflowBlock)]) -> (tempfile::TempDir, PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap().join("profiles");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
    let rs = RotateState::new(&root);
    rs.ensure().unwrap();
    let mut l = RotateLedger {
        live: Some(login().as_str().to_string()),
        ..RotateLedger::default()
    };
    for (n, b) in blocks {
        l.overflow_blocked.insert((*n).to_string(), b.clone());
    }
    rs.save_ledger(&l).unwrap();
    (tmp, root)
}

#[test]
fn the_ledger_is_read_for_the_login_and_a_lift_ends_the_wait() {
    let now = crate::commands::profile::fsx::now();
    let b = spend(now - 60, now + 2 * DAY);
    let (_tmp, root) = root_with(&[(login().as_str(), b)]);
    let mut w = CreditBlock::new(root.clone(), login());
    assert_eq!(w.ended(), None, "the baseline");
    let rs = RotateState::new(&root);
    let mut l = rs.load_ledger().unwrap().unwrap();
    l.overflow_blocked.clear();
    rs.save_ledger(&l).unwrap();
    assert_eq!(w.ended(), Some(BlockEnd::Lifted), "the block was lifted");
}

#[test]
fn a_ledger_that_cannot_be_read_is_no_reading() {
    let now = crate::commands::profile::fsx::now();
    let b = spend(now - 60, now + 2 * DAY);
    let (_tmp, root) = root_with(&[(login().as_str(), b)]);
    let mut w = CreditBlock::new(root.clone(), login());
    assert_eq!(w.ended(), None, "the baseline");
    let ledger = RotateState::new(&root).ledger;
    std::fs::write(&ledger, "not json").unwrap();
    assert_eq!(w.ended(), None, "an unreadable ledger ends nothing");
    std::fs::remove_file(&ledger).unwrap();
    assert_eq!(w.ended(), None, "nor does a missing one");
}

// --- When a step under an inherited profile may take the wait ---------------

/// Holds `.rotator/lock` under `root`, as a running rotator does (the
/// external rotator's lock, which `rotate::daemon::running` reads).
fn rotator_running(root: &Path) -> std::fs::File {
    use std::os::fd::AsRawFd;
    let dir = root.join(".rotator");
    std::fs::create_dir_all(&dir).unwrap();
    let lock = dir.join("lock");
    std::fs::write(&lock, "").unwrap();
    let holder = std::fs::File::open(&lock).unwrap();
    // SAFETY: `holder` is an open descriptor for the life of this call.
    let got = unsafe { libc::flock(holder.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    assert_eq!(got, 0, "the test holds the rotator's lock");
    holder
}

/// Writes the auto-switch settings file under `root`, privately.
fn settings(root: &Path, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    let file = root.join(".auto-switch");
    std::fs::write(&file, body).unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
}

#[test]
fn the_wait_is_taken_only_while_a_rotator_will_lift_the_block() {
    let now = crate::commands::profile::fsx::now();
    // The step's own block stands in the ledger in every case below: what
    // decides is the rotator's state, never that block.
    let (_tmp, root) = root_with(&[(login().as_str(), spend(now - 60, now + 2 * DAY))]);
    settings(&root, "enabled=on\noverflow=team-credits:1\n");
    assert!(!rotator_lifts(&root), "no rotator running");
    let held = rotator_running(&root);
    assert!(rotator_lifts(&root), "a running rotator");
    settings(&root, "enabled=off\noverflow=team-credits:1\n");
    assert!(!rotator_lifts(&root), "a rotator the settings leave idle");
    settings(&root, "enabled=on\noverflow=team-credits:1\n");
    std::fs::remove_file(RotateState::new(&root).ledger).unwrap();
    assert!(!rotator_lifts(&root), "no rotate ledger yet");
    drop(held);
}
