//! Issue #3763: a `$HOME/.claude` step whose limit stores no block, through
//! the real binary and `rerun::attempts`, leaves the rotate ledger and the
//! rotate log as they were, says on stderr that nothing was stored, and ends
//! as a step with a known login ends: the same exit code after the same
//! number of `claude` calls.
//!
//! - Case A: a spend limit on a step whose live login is not recorded
//!   anywhere (the `(None, None)` arm, `note_no_login`). The same step with
//!   `X` recorded as live writes a block, one line in the rotate log and one
//!   ALERT on stderr. The unknown-login step must give the same number of
//!   stderr lines, so a missing `note_no_login` call fails the test.
//! - Case B: a failed output read as a usage limit whose kind cannot be read
//!   (`note_no_kind`). With no limit message there is no wait to plan, so
//!   the step ends on its one failed call, as it does with a known login.
//!   It must give one stderr line more than a failure that is not a usage
//!   limit, so a missing `note_no_kind` call fails the test.
//!
//! Each case runs on its own fixture: a private HOME and profile root, a
//! stand-in `claude`, and a seeded ledger that names no live login, has no
//! last cycle and no swap record, beside a rotate log with one line. The
//! tests count bytes, lines and calls; they pin no wording. Lines are counted
//! outside the usage-limit wait log, whose `progress` lines depend on timing.

#![cfg(unix)]

use crate::issue_1618_fixture::{Fixture, SPEND_TEXT, describe, private_file, text, wait_lines};
use crate::issue_1618_wait_profiles::with_profiles;
use crate::issue_1801_capacity_wait::x_is_live;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

/// A usage limit by the failure classifier, with no line any harness's
/// limit message reads, so its kind is not read. The `rotate` module's
/// #3763 tests confirm that reading in the crate.
const NO_KIND_TEXT: &str = "Error: quota exceeded";

/// A failed output that the classifier does not read as a usage limit.
const PLAIN_FAILURE_TEXT: &str = "Error: the build broke";

fn rotate_dir(f: &Fixture) -> PathBuf {
    f.profiles.join(".auto-switch.d").join("rotate")
}

fn ledger(f: &Fixture) -> Vec<u8> {
    fs::read(rotate_dir(f).join("ledger.json")).unwrap()
}

fn log_len(f: &Fixture) -> u64 {
    fs::metadata(rotate_dir(f).join("rotate.log"))
        .map(|m| m.len())
        .unwrap_or(0)
}

/// Whether the ledger holds at least one block.
fn has_block(ledger: &[u8]) -> bool {
    let l: serde_json::Value = serde_json::from_slice(ledger).unwrap();
    l["overflow_blocked"]
        .as_object()
        .is_some_and(|m| !m.is_empty())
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

/// The number of stderr lines outside the usage-limit wait log.
fn other_lines(out: &Output) -> usize {
    text(&out.stderr).lines().count() - wait_lines(out).len()
}

/// How a step ended: its exit code, the stub's call count, and
/// [`other_lines`].
type Ending = (Option<i32>, u32, usize);

/// Runs `message` with no live login recorded, checks that the ledger and
/// the rotate log are left as they were, and returns how the step ended.
fn unknown_login_run(message: &str) -> Ending {
    let f = with_profiles();
    seed_unknown_live(&f);
    let before = ledger(&f);
    let log = log_len(&f);
    let out = run(&f, message);
    assert_eq!(
        ledger(&f),
        before,
        "the ledger is left as it was: {}",
        describe(&out)
    );
    assert!(!has_block(&before), "{}", describe(&out));
    assert_eq!(
        log_len(&f),
        log,
        "the rotate log is unchanged: {}",
        describe(&out)
    );
    (out.status.code(), f.count("0"), other_lines(&out))
}

/// The same step with `X` recorded as live. Returns how it ended, whether
/// its ledger gained a block, and whether its rotate log grew.
fn known_login_run(message: &str) -> (Ending, bool, bool) {
    let f = with_profiles();
    x_is_live(&f);
    let before = ledger(&f);
    let log = log_len(&f);
    let out = run(&f, message);
    let blocked = !has_block(&before) && has_block(&ledger(&f));
    (
        (out.status.code(), f.count("0"), other_lines(&out)),
        blocked,
        log_len(&f) > log,
    )
}

#[test]
fn a_spend_limit_with_no_login_to_name_leaves_the_ledger_and_log_alone() {
    let ending = unknown_login_run(SPEND_TEXT);
    assert_eq!(
        (ending.0, ending.1),
        (Some(0), 2),
        "the limit is waited out and retried"
    );
    let (known, blocked, logged) = known_login_run(SPEND_TEXT);
    assert!(blocked, "with a known login the step writes a block");
    assert!(
        logged,
        "with a known login the step writes to the rotate log"
    );
    // The known run's one outcome line is its ALERT; the unknown run's is
    // the stderr-only note. Without the note the counts differ.
    assert_eq!(ending, known);
}

#[test]
fn a_limit_whose_kind_is_not_read_leaves_the_ledger_and_log_alone() {
    let ending = unknown_login_run(NO_KIND_TEXT);
    assert_eq!(ending.1, 1, "one call, with no wait to plan");
    let (known, blocked, logged) = known_login_run(NO_KIND_TEXT);
    assert!(!blocked && !logged, "no kind, no block, with any login");
    assert_eq!(ending, known);
    // A failure that is not a usage limit gives no note: the no-kind run
    // has exactly one line more.
    let plain = unknown_login_run(PLAIN_FAILURE_TEXT);
    assert_eq!((plain.0, plain.1), (ending.0, ending.1));
    assert_eq!(ending.2, plain.2 + 1, "the no-kind note is printed once");
}
