//! Issue #3755: the lines a step writes when it stores no block and no other
//! line would say why. Wired from `step_block.rs`, which is near its
//! 400-line budget.
//!
//! Each reason is a fixed string. A line names at most a parsed
//! [`ProfileName`] and a [`LimitKind`]'s own noun: no limit-message text, no
//! path and no process output reach stderr or the rotate log through it.

use super::super::ledger::RotateState;
use super::report;
use crate::commands::profile::auto_switch::kit::exists;
use crate::commands::profile::name::ProfileName;
use crate::commands::recipe::run::limit_patterns::LimitKind;
use std::path::Path;

/// No login could be read for the attempt, under the ledger's root or the
/// step's own.
pub const NO_LOGIN: &str = "live login unknown";
/// The output was a usage limit, but its kind could not be read.
pub const NO_KIND: &str = "limit kind not read";
/// A block for the login already stands, and it is kept as it is (#3524).
pub(super) const STANDS: &str = "a block already stands";
/// The ledger went away between the check and the lock.
pub(super) const GONE: &str = "rotate ledger gone";

/// One line on the step's stderr. Under test it is also kept for this
/// thread, because the test harness captures `eprintln!` above the file
/// descriptor.
pub(super) fn stderr_line(line: &str) {
    eprintln!("{line}");
    #[cfg(test)]
    SAID.with(|s| s.borrow_mut().push(line.to_string()));
}

#[cfg(test)]
thread_local! {
    /// The lines [`stderr_line`] wrote on this thread.
    pub(in crate::commands::profile::rotate) static SAID: std::cell::RefCell<Vec<String>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// One line on stderr, and in the rotate log under `root` when its ledger
/// exists. A host with no ledger gets the stderr line only, so a step never
/// creates the rotator's state.
fn say(root: Option<&Path>, at: i64, line: &str) {
    match root.map(RotateState::new) {
        Some(rs) if exists(&rs.ledger) => report(&rs, at, line),
        _ => stderr_line(line),
    }
}

/// A `$HOME/.claude` step met a limit of `kind` and no login could be told
/// for its attempt, so nothing was blocked.
pub fn note_no_login(root: &Path, at: i64, kind: LimitKind) {
    let line = format!(
        "amplihack: {} not blocked on any login ({NO_LOGIN})",
        kind.noun()
    );
    say(Some(root), at, &line);
}

/// A step met a usage limit whose kind could not be read, so nothing was
/// blocked. `root` is the ledger's root, or `None` when the step has none.
pub fn note_no_kind(root: Option<&Path>, at: i64) {
    say(
        root,
        at,
        &format!("amplihack: usage limit not blocked on any login ({NO_KIND})"),
    );
}

/// On the step's stderr only: `login`'s limit of `kind` stored no new block
/// for `why`, one of [`STANDS`] and [`GONE`]. Not in the rotate log, so a
/// run of failing steps on one blocked login does not fill it.
pub(super) fn not_stored_line(login: &ProfileName, kind: LimitKind, why: &str) -> String {
    format!(
        "amplihack: login {login} {} not blocked again ({why})",
        kind.noun()
    )
}
