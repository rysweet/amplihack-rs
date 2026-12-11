//! Issue #3768: a `$HOME/.claude` step's one-model credit wait holds back a
//! login change only while a rotator is rotating logins for the root
//! (`ModelRecord::holds_change`). The ledger's `live` is written by the
//! rotator alone, so with no rotator running it can name a login
//! `$HOME/.claude` no longer holds, and the wait keeps the gate it had
//! before #3768. The ledger is a real one in a private temporary profile
//! root; the rotator is the external rotator's lock, which
//! `rotate::daemon::running` reads.

use super::ModelRecord;
use crate::commands::profile::fsx;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::ledger::{RotateLedger, RotateState};
use crate::commands::recipe::run::limit_patterns::LimitModel;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

const DAY: i64 = 86_400;

fn n(s: &str) -> ProfileName {
    ProfileName::parse(s).unwrap()
}

/// A private profile root whose ledger names `live` as live and holds a
/// standing credit record for Fable on `X`, as the step on `X` wrote it.
fn root_with_live(live: &str) -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap().join("profiles");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
    let rs = RotateState::new(&root);
    rs.ensure().unwrap();
    let at = fsx::now() - 60;
    let mut v = serde_json::to_value(RotateLedger {
        live: Some(live.to_string()),
        ..RotateLedger::default()
    })
    .unwrap();
    v["model_limits"] = serde_json::json!({
        "X": { "Fable": { "at": at, "until": at + 20 * DAY, "stated": true, "credit": true } }
    });
    let l: RotateLedger = serde_json::from_value(v).unwrap();
    rs.save_ledger(&l).unwrap();
    settings(&root, "enabled=on\n");
    (tmp, root)
}

/// Writes the auto-switch settings file under `root`, privately.
fn settings(root: &Path, body: &str) {
    let file = root.join(".auto-switch");
    std::fs::write(&file, body).unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
}

/// Holds `.rotator/lock` under `root`, as a running rotator does.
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

#[test]
fn a_ledger_naming_the_recorded_login_holds_the_change_only_while_a_rotator_runs() {
    let (_tmp, root) = root_with_live("X");
    let rec = ModelRecord::new(root.clone(), n("X"), LimitModel::Fable, false);
    assert!(
        !rec.holds_change(),
        "no rotator: `live` may be stale, so the wait keeps its old gate"
    );
    let held = rotator_running(&root);
    assert!(rec.holds_change(), "a running rotator keeps `live` current");
    settings(&root, "enabled=off\n");
    assert!(
        !rec.holds_change(),
        "a rotator auto-switch leaves idle records no change"
    );
    drop(held);
}

#[test]
fn a_ledger_naming_a_free_login_never_holds_the_change() {
    let (_tmp, root) = root_with_live("Y");
    let rec = ModelRecord::new(root.clone(), n("X"), LimitModel::Fable, false);
    assert!(!rec.holds_change(), "no rotator");
    let held = rotator_running(&root);
    assert!(!rec.holds_change(), "Y holds no record for Fable");
    drop(held);
}

#[test]
fn an_unreadable_ledger_holds_the_change_only_while_a_rotator_runs() {
    let (_tmp, root) = root_with_live("X");
    std::fs::write(RotateState::new(&root).ledger, "not json").unwrap();
    let rec = ModelRecord::new(root.clone(), n("X"), LimitModel::Fable, false);
    assert!(!rec.holds_change(), "no rotator");
    let held = rotator_running(&root);
    assert!(rec.holds_change(), "a running rotator, and no reading");
    drop(held);
}

/// Removes the record for Fable on `X` from the ledger under `root`, as the
/// rotator does when a call naming the model is accepted.
fn end_record(root: &Path) {
    let rs = RotateState::new(root);
    let mut l = rs.load_ledger().unwrap().unwrap();
    l.model_limits.remove("X", LimitModel::Fable);
    rs.save_ledger(&l).unwrap();
}

#[test]
fn a_record_ended_before_the_first_reading_ends_a_wait_whose_write_left_it_standing() {
    let (_tmp, root) = root_with_live("Y");
    end_record(&root);
    let mut rec = ModelRecord::new(root.clone(), n("X"), LimitModel::Fable, true);
    assert!(
        rec.ended(),
        "the step's write is the first reading, so an end before the wait reads still counts"
    );
}

#[test]
fn a_wait_with_no_write_of_its_own_needs_a_standing_reading_first() {
    let (_tmp, root) = root_with_live("Y");
    end_record(&root);
    let mut rec = ModelRecord::new(root.clone(), n("X"), LimitModel::Fable, false);
    assert!(
        !rec.ended(),
        "a handed-on or unwritten record never read standing"
    );
}

#[test]
fn a_record_still_standing_does_not_end_the_wait() {
    let (_tmp, root) = root_with_live("Y");
    let mut rec = ModelRecord::new(root.clone(), n("X"), LimitModel::Fable, true);
    assert!(!rec.ended());
    end_record(&root);
    assert!(rec.ended());
}
