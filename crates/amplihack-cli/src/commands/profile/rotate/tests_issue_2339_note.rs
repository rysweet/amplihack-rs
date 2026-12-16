//! Issue #2339: the note `amplihack install` prints for a rotator on
//! another binary reads the follow claim, as `rotate status` does. Asserts
//! on the note's case, never its text.

use super::super::follow::installed_link;
use super::super::ledger::RotateState;
use super::super::self_record;
use super::{ForeignNote, foreign_note};
use std::os::unix::fs::PermissionsExt;

const PID: u32 = 4242;

fn root() -> (tempfile::TempDir, RotateState) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("root");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
    let rs = RotateState::new(&root);
    rs.ensure().unwrap();
    (dir, rs)
}

#[test]
fn a_rotator_that_follows_the_published_link_is_told_it_switches() {
    let (dir, rs) = root();
    let home = dir.path().join("home");
    self_record::write(&rs, PID, 5, Some(&installed_link(&home))).unwrap();
    assert_eq!(
        foreign_note(&rs, PID, Some(&home)),
        ForeignNote::Switches(PID)
    );
}

#[test]
fn any_other_rotator_is_told_to_restart() {
    let (dir, rs) = root();
    let home = dir.path().join("home");
    let restart = ForeignNote::Restart(PID);
    assert_eq!(foreign_note(&rs, PID, Some(&home)), restart, "no record");
    self_record::write(&rs, PID, 5, None).unwrap();
    assert_eq!(foreign_note(&rs, PID, Some(&home)), restart, "no claim");
    let build = dir.path().join("checkout/amplihack");
    self_record::write(&rs, PID, 5, Some(&build)).unwrap();
    assert_eq!(foreign_note(&rs, PID, Some(&home)), restart, "another path");
    self_record::write(&rs, PID, 5, Some(&installed_link(&home))).unwrap();
    let other = ForeignNote::Restart(PID + 1);
    assert_eq!(foreign_note(&rs, PID + 1, Some(&home)), other, "other pid");
    assert_eq!(foreign_note(&rs, PID, None), restart, "no home");
    self_record::stop_following(&rs, PID).unwrap();
    assert_eq!(foreign_note(&rs, PID, Some(&home)), restart, "exec failed");
}
