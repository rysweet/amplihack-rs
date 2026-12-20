//! Issues #3537 and #3997: on a host with no running rotator, a mark an
//! older binary left in the rotate ledger keeps no login out of
//! auto-switch, whatever the login's stored reading shows: the takeover
//! check counts any login the selection could choose once its readings
//! allow (issue #1801).
//!
//! A private profile root in a temporary folder holds `a` (the step's own
//! login), `b` (a plan login the old ledger marks until the first of next
//! month, as an older binary wrote for a spend limit with no stated reset)
//! and `c` (a credit login marked in `overflow=`, so the selection's list of
//! logins kept out is read; the overflow gate is closed, so `c` itself never
//! counts). No rotator runs and none is started. The tests assert on the
//! takeover check and that list; they pin no wording and use no timer.
//! The old mark is written as raw JSON, as an older binary saved it.
//!
//! Wired from `takeover.rs`.

use super::super::config::{self, FileState};
use super::super::fsx;
use super::super::overflow_inputs::OverflowInputs;
use super::another_login_with;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::GateSource;
use crate::commands::profile::rotate::ledger::RotateState;
use crate::commands::profile::store::ProfileStore;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

fn private(path: &Path, body: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, body).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
}

/// The store, with an old ledger that marks `b` from an hour ago to a month
/// ahead, and `b`'s stored reading taken a minute ago with its week at
/// `week`.
fn fleet(tmp: &tempfile::TempDir, week: f64) -> ProfileStore {
    fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let store = ProfileStore::new(tmp.path().join("root"));
    for n in ["a", "b", "c"] {
        store.add(&ProfileName::parse(n).unwrap()).unwrap();
        private(
            &store.root().join(n).join(".credentials.json"),
            r#"{"claudeAiOauth":{"accessToken":"t"}}"#,
        );
    }
    fs::set_permissions(store.root(), fs::Permissions::from_mode(0o700)).unwrap();
    private(
        &store.root().join(".auto-switch"),
        "enabled=on\nthreshold=90\nexclude=\noverflow=c\n",
    );
    let now = fsx::now();
    let at = now - 3_600;
    let rs = RotateState::new(store.root());
    rs.ensure().unwrap();
    let old = serde_json::json!({
        "version": 1,
        "live": "a",
        "alert": null,
        "overflow_blocked": {"b": {
            "at": at, "until": now + 30 * 86_400, "reason": "spend_limit", "kind": "spend_limit",
        }},
    });
    private(&rs.ledger, &old.to_string());
    let body = serde_json::json!({
        "version": 1,
        "accounts": {"b": {
            "five_hour": {"used_percentage": 20.0, "resets_at": now + 7_200},
            "seven_day": {"used_percentage": week, "resets_at": now + 3 * 86_400},
            "observed_at": now - 60,
            "source": "statusline",
        }},
    });
    private(
        &store.root().join(".auto-switch.d").join("usage.json"),
        &body.to_string(),
    );
    fs::set_permissions(
        store.root().join(".auto-switch.d"),
        fs::Permissions::from_mode(0o700),
    )
    .unwrap();
    store
}

/// The takeover check for a step on `a`, and the selection's list of logins
/// kept out, with the overflow gate closed.
fn read(store: &ProfileStore) -> (bool, Vec<String>) {
    let FileState::Valid(cfg) = config::read(store.root()) else {
        panic!("the test config must be valid");
    };
    let gate = (None, GateSource::Closed("test".to_string()));
    let inputs = OverflowInputs::load_with_gate(store.root(), &cfg, gate, fsx::now());
    let takes_over = another_login_with(store, Some("a"), &cfg, &inputs).unwrap_or(false);
    (takes_over, inputs.blocked)
}

#[test]
fn an_old_ledger_mark_keeps_no_plan_login_out_of_auto_switch() {
    for week in [40.0, 100.0] {
        let tmp = tempfile::tempdir().unwrap();
        let store = fleet(&tmp, week);
        let (takes_over, kept_out) = read(&store);
        assert!(takes_over, "week {week}: b can take over");
        assert!(kept_out.is_empty(), "week {week}: {kept_out:?}");
    }
}
