//! Issue #3157, minor finding 6 of round 11: `rotate status` gives the
//! running rotator's shared live folder from its start-up record
//! (`rotator.json`). Wired from `status_fields.rs`.

use super::shared_live_line;
use crate::commands::profile::rotate::daemon::DaemonState;
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::reporter;
use crate::commands::profile::rotate::ledger::RotateState;
use crate::commands::profile::rotate::self_record;
use crate::commands::profile::rotate::settings::SharedLive;

/// The folder is given for a running rotator whose record holds it, and
/// not when that rotator runs without the setting.
#[test]
fn rotate_status_gives_the_running_rotators_folder() {
    let t = tempfile::tempdir().unwrap();
    let rs = RotateState::new(t.path());
    rs.ensure().unwrap();
    let folder = t.path().join("live");
    let mut s = reporter();
    s.shared_live = SharedLive::of(Some(&folder));
    self_record::write_with(&rs, 4242, &s, None).unwrap();
    let shown = folder.to_string_lossy().into_owned();
    let line = shared_live_line(t.path(), DaemonState::Running(4242));
    assert!(line.contains(&shown), "{line}");
    s.shared_live = SharedLive::default();
    self_record::write_with(&rs, 4242, &s, None).unwrap();
    let line = shared_live_line(t.path(), DaemonState::Running(4242));
    assert!(!line.contains(&shown), "{line}");
}
