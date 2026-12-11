//! Issue #3763: a `$HOME/.claude` step whose limit stores no block, through
//! the real binary and `rerun::attempts`, leaves the rotate ledger and the
//! rotate log as they were, and ends as a step with a known login ends: the
//! same exit code after the same number of `claude` calls.
//!
//! - Case A: a spend limit on a step whose live login is not recorded
//!   anywhere (the `(None, None)` arm, `note_no_login`).
//! - Case B: a failed output read as a usage limit whose kind cannot be read
//!   (`note_no_kind`). With no limit message there is no wait to plan, so
//!   the step ends on its one failed call, as it does with a known login.
//!
//! Each case runs on its own fixture: a private HOME and profile root, a
//! stand-in `claude`, and a seeded ledger that names no live login, has no
//! last cycle and no swap record, beside a rotate log with one line. The
//! same case is run again with `X` recorded as live, and the stub's call
//! count must match. The tests count bytes and calls; they pin no wording.

#![cfg(unix)]

use crate::issue_1618_fixture::{Fixture, SPEND_TEXT, describe, private_file};
use crate::issue_1618_wait_profiles::with_profiles;
use crate::issue_1801_capacity_wait::x_is_live;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

/// A usage limit by the failure classifier, with no line any harness's
/// limit message reads, so its kind is not read. The `rotate` module's
/// #3763 tests confirm that reading in the crate.
const NO_KIND_TEXT: &str = "Error: quota exceeded";

fn rotate_dir(f: &Fixture) -> PathBuf {
    f.profiles.join(".auto-switch.d").join("rotate")
}

/// A valid ledger with no live login and no last cycle, and a rotate log
/// with one line. No swap record is written.
fn seed_unknown_live(f: &Fixture) {
    let dir = rotate_dir(f);
    for d in [f.profiles.join(".auto-switch.d"), dir.clone()] {
        fs::create_dir_all(&d).unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&d, fs::Permissions::from_mode(0o700)).unwrap();
    }
    private_file(
        &dir.join("ledger.json"),
        r#"{"version":1,"live":null,"alert":null}"#,
    );
    private_file(&dir.join("rotate.log"), "1792332000 seeded\n");
}

fn home_step(f: &Fixture, message: &str) -> Command {
    fs::create_dir_all(f.home.join(".claude")).unwrap();
    let mut c = f.step();
    c.env_remove("CLAUDE_CONFIG_DIR")
        .env("LIMIT_MESSAGE", message)
        .env("LIMIT_CALLS", "1");
    c
}

/// Runs the step; a wait with no deadline ends on a login change in
/// `$HOME/.claude`.
fn run(f: &Fixture, message: &str) -> Output {
    let mut c = home_step(f, message);
    f.run_with_a_login_change_in(&f.home.join(".claude"), &mut c)
}

/// How a step ended: its exit code and the stub's call count.
type Ending = (Option<i32>, u32);

/// Runs `message` with no live login recorded, checks that the ledger and
/// the rotate log are left as they were, and returns how the step ended.
fn unknown_login_run(message: &str) -> Ending {
    let f = with_profiles();
    seed_unknown_live(&f);
    let ledger = fs::read(rotate_dir(&f).join("ledger.json")).unwrap();
    let log = fs::metadata(rotate_dir(&f).join("rotate.log"))
        .unwrap()
        .len();
    let out = run(&f, message);
    assert_eq!(
        fs::read(rotate_dir(&f).join("ledger.json")).unwrap(),
        ledger,
        "the ledger is left as it was: {}",
        describe(&out)
    );
    let l: serde_json::Value = serde_json::from_slice(&ledger).unwrap();
    assert!(
        l["overflow_blocked"]
            .as_object()
            .is_none_or(serde_json::Map::is_empty),
        "{l}"
    );
    assert_eq!(
        fs::metadata(rotate_dir(&f).join("rotate.log"))
            .unwrap()
            .len(),
        log,
        "the rotate log is unchanged: {}",
        describe(&out)
    );
    (out.status.code(), f.count("0"))
}

/// The same step with `X` recorded as live.
fn known_login_run(message: &str) -> Ending {
    let f = with_profiles();
    x_is_live(&f);
    let out = run(&f, message);
    (out.status.code(), f.count("0"))
}

#[test]
fn a_spend_limit_with_no_login_to_name_leaves_the_ledger_and_log_alone() {
    let ending = unknown_login_run(SPEND_TEXT);
    assert_eq!(ending, (Some(0), 2), "the limit is waited out and retried");
    assert_eq!(ending, known_login_run(SPEND_TEXT));
}

#[test]
fn a_limit_whose_kind_is_not_read_leaves_the_ledger_and_log_alone() {
    let ending = unknown_login_run(NO_KIND_TEXT);
    assert_eq!(ending.1, 1, "one call, with no wait to plan");
    assert_eq!(ending, known_login_run(NO_KIND_TEXT));
}
