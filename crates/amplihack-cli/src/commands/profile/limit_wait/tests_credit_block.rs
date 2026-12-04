//! Issue #3627: which readings of the block on a credit login end that
//! login's spend-limit wait (`CreditBlock`). Only a block read standing and
//! then gone, or ended, before its own `until` does. The readings are
//! written by the test, as the rotate ledger would hold them, and the last
//! two cases read a real ledger in a private temporary profile root.

use super::CreditBlock;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::ledger::{OverflowBlock, RotateLedger, RotateState};
use std::path::PathBuf;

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
    assert!(!w.read(Some(&b), NOW), "the baseline");
    assert!(!w.read(Some(&b), NOW + 300), "still standing");
    // The rotator's accepted call ends it, and the save prunes it.
    assert!(w.read(None, NOW + 600), "gone before its end");
}

#[test]
fn a_block_ended_in_place_before_its_end_ends_the_wait() {
    let mut w = watch();
    assert!(!w.read(Some(&spend(NOW - 60, NOW + 2 * DAY)), NOW));
    // Lifted to the accepted call's time and not yet pruned.
    let ended = spend(NOW - 60, NOW + 500);
    assert!(w.read(Some(&ended), NOW + 600));
}

#[test]
fn a_block_that_runs_out_at_its_own_end_ends_nothing() {
    let mut w = watch();
    let b = spend(NOW - 60, NOW + 2 * DAY);
    assert!(!w.read(Some(&b), NOW));
    assert!(!w.read(None, NOW + 2 * DAY), "the date in the message");
    assert!(!w.read(Some(&b), NOW + 3 * DAY), "nor after it");
}

#[test]
fn no_block_read_standing_ends_nothing() {
    let mut w = watch();
    assert!(!w.read(None, NOW));
    assert!(!w.read(None, NOW + 600));
    let old = spend(NOW - 2 * DAY, NOW - DAY);
    assert!(!w.read(Some(&old), NOW + 900), "one that had already ended");
}

#[test]
fn a_newer_block_becomes_the_baseline() {
    let mut w = watch();
    assert!(!w.read(Some(&spend(NOW - 60, NOW + 2 * DAY)), NOW));
    // The login declined again: a later spend limit wrote a new block.
    let newer = spend(NOW + 500, NOW + 500 + DAY);
    assert!(!w.read(Some(&newer), NOW + 600));
    // That block is lifted: the wait ends.
    assert!(w.read(None, NOW + 900));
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
    assert!(!w.lifted(), "the baseline");
    let rs = RotateState::new(&root);
    let mut l = rs.load_ledger().unwrap().unwrap();
    l.overflow_blocked.clear();
    rs.save_ledger(&l).unwrap();
    assert!(w.lifted(), "the block was lifted");
}

#[test]
fn a_ledger_that_cannot_be_read_is_no_reading() {
    let now = crate::commands::profile::fsx::now();
    let b = spend(now - 60, now + 2 * DAY);
    let (_tmp, root) = root_with(&[(login().as_str(), b)]);
    let mut w = CreditBlock::new(root.clone(), login());
    assert!(!w.lifted(), "the baseline");
    let ledger = RotateState::new(&root).ledger;
    std::fs::write(&ledger, "not json").unwrap();
    assert!(!w.lifted(), "an unreadable ledger lifts nothing");
    std::fs::remove_file(&ledger).unwrap();
    assert!(!w.lifted(), "nor does a missing one");
}

/// A step not on `$HOME/.claude` takes the credit-login wait only while the
/// block on its login stands (`Waiter::credit_wait_can_end`).
#[test]
fn a_block_stands_only_while_the_ledger_holds_it_before_its_end() {
    let now = crate::commands::profile::fsx::now();
    let (_tmp, root) = root_with(&[(login().as_str(), spend(now - 60, now + 2 * DAY))]);
    assert!(super::stands(&root, &login()), "a standing block");
    let other = ProfileName::parse("other-credits").unwrap();
    assert!(!super::stands(&root, &other), "no block on another login");
    let (_ended_tmp, ended) = root_with(&[(login().as_str(), spend(now - DAY, now - 60))]);
    assert!(!super::stands(&ended, &login()), "a block past its end");
    let ledger = RotateState::new(&root).ledger;
    std::fs::write(&ledger, "not json").unwrap();
    assert!(!super::stands(&root, &login()), "an unreadable ledger");
    std::fs::remove_file(&ledger).unwrap();
    assert!(!super::stands(&root, &login()), "no ledger");
}
