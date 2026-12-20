//! Issue #3537: on a host with no running rotator, a step's spend block on a
//! plan login ends for auto-switch once the login's stored reading, taken
//! after the block, shows both windows below 100%.
//!
//! A private profile root in a temporary folder holds `a` (the step's own
//! login), `b` (a plan login a step blocked until the first of next month,
//! as a spend limit with no stated reset is) and `c` (a credit login marked
//! in `overflow=`, so the selection's blocked list is read; the overflow
//! gate is closed, so `c` itself never counts). No rotator runs and none is
//! started. The tests assert on the takeover check and the selection's
//! blocked list; they pin no wording and use no timer.
//!
//! Wired from `takeover.rs`.

use super::super::config::{self, FileState};
use super::super::fsx;
use super::super::overflow_inputs::OverflowInputs;
use super::another_login_with;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::GateSource;
use crate::commands::profile::rotate::ledger::{
    OverflowBlock, RotateLedger, RotateState, spend_reset,
};
use crate::commands::profile::store::ProfileStore;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

fn private(path: &Path, body: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, body).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
}

/// The store, with `b` blocked by a step's spend block written an hour ago,
/// and `b`'s stored reading taken a minute ago with its week at `week`.
fn fleet(tmp: &tempfile::TempDir, week: f64) -> ProfileStore {
    let at = fsx::now() - 3_600;
    fleet_with(
        tmp,
        week,
        OverflowBlock {
            kind: Some("spend_limit".into()),
            ..OverflowBlock::spend_limit_until(at, spend_reset(at))
        },
    )
}

/// [`fleet`], with `b` blocked by `block`.
fn fleet_with(tmp: &tempfile::TempDir, week: f64, block: OverflowBlock) -> ProfileStore {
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
    let rs = RotateState::new(store.root());
    rs.ensure().unwrap();
    let mut l = RotateLedger {
        live: Some("a".into()),
        ..RotateLedger::default()
    };
    l.overflow_blocked.insert("b".into(), block);
    rs.save_ledger(&l).unwrap();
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

/// The takeover check for a step on `a`, and the selection's blocked list,
/// with the overflow gate closed.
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
fn a_later_reading_with_room_makes_the_plan_login_available_to_auto_switch() {
    let tmp = tempfile::tempdir().unwrap();
    let store = fleet(&tmp, 40.0);
    let (takes_over, blocked) = read(&store);
    assert!(takes_over, "b can take over");
    assert!(!blocked.iter().any(|n| n == "b"), "{blocked:?}");
    let l = RotateState::new(store.root())
        .load_ledger()
        .unwrap()
        .unwrap();
    assert!(
        l.overflow_blocked.contains_key("b"),
        "read-only: the ledger is not rewritten"
    );
}

#[test]
fn a_later_reading_with_a_full_window_keeps_the_plan_login_blocked() {
    let tmp = tempfile::tempdir().unwrap();
    let store = fleet(&tmp, 100.0);
    let (takes_over, blocked) = read(&store);
    assert!(!takes_over, "b stays blocked");
    assert!(blocked.iter().any(|n| n == "b"), "{blocked:?}");
}

/// Issue #3994: a step's weekly block that states the step's model (Fable)
/// stands for auto-switch whatever the stored reading shows. Only the
/// rotator's cycle ends it, and that cycle leaves the record of a limit on
/// Fable in its place; a stored reading cannot leave that record, so ending
/// the block here would offer `b` to the next step on Fable.
#[test]
fn a_block_that_states_a_model_stands_on_a_stored_reading_with_room() {
    let tmp = tempfile::tempdir().unwrap();
    let at = fsx::now() - 3_600;
    let block = OverflowBlock {
        kind: Some("week_limit".into()),
        model: Some("Fable".into()),
        ..OverflowBlock::spend_limit_until(at, at + 3 * 86_400)
    };
    let store = fleet_with(&tmp, 40.0, block.clone());
    let (takes_over, blocked) = read(&store);
    assert!(!takes_over, "b stays blocked for a step on Fable");
    assert!(blocked.iter().any(|n| n == "b"), "{blocked:?}");
    // Its twin with no model ends on the same reading, as before.
    let tmp = tempfile::tempdir().unwrap();
    let store = fleet_with(
        &tmp,
        40.0,
        OverflowBlock {
            model: None,
            ..block
        },
    );
    let (takes_over, blocked) = read(&store);
    assert!(takes_over, "b can take over");
    assert!(!blocked.iter().any(|n| n == "b"), "{blocked:?}");
}
