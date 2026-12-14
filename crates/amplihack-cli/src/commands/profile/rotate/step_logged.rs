//! Issue #3392: `amplihack profile note-limit` records a limit stop with
//! the writers recipe and agent steps use, but no one reads its stderr: the
//! `limit-resume` hook starts it with stderr closed and does not wait for
//! it. While [`every_outcome_logged`] runs, an outcome those writers give
//! on stderr only (a block that already stands, a ledger gone before the
//! load, a block or model record handed to a busy rotator) is written to
//! the rotate log as well, so the command's every outcome leaves one line
//! there. A step's own run is unchanged.

use super::super::ledger::RotateState;
use super::report;
use std::cell::Cell;

thread_local! {
    static LOGGED: Cell<bool> = const { Cell::new(false) };
}

/// Runs `f` with every stderr-only outcome also written to the rotate log.
pub fn every_outcome_logged<T>(f: impl FnOnce() -> T) -> T {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            LOGGED.with(|l| l.set(false));
        }
    }
    LOGGED.with(|l| l.set(true));
    let _reset = Reset;
    f()
}

/// An outcome given on stderr only by `stderr`, unless
/// [`every_outcome_logged`] is running, when it goes to stderr and the
/// rotate log under `rs` alike.
pub(super) fn stderr_only(rs: &RotateState, at: i64, line: &str, stderr: fn(&str)) {
    if LOGGED.with(Cell::get) {
        report(rs, at, line);
    } else {
        stderr(line);
    }
}

/// Prints `line` on stderr.
pub(super) fn print(line: &str) {
    eprintln!("{line}");
}
