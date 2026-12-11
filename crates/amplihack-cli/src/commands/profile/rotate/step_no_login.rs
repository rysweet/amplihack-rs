//! Issue #3755: the lines a step writes when it stores no block and no other
//! line would say why. Wired from `step_block.rs`, which is near its
//! 400-line budget.
//!
//! Each reason is a fixed string. A line names at most a parsed
//! [`ProfileName`] and a [`LimitKind`]'s own noun: no limit-message text, no
//! path and no process output reach stderr through it. Issue #3763: every
//! line here goes to the step's stderr only, never to the rotate log, so a
//! run of failing steps does not fill the log. The rotate log is the
//! rotator's record, and these lines name no login it could act on.

use crate::commands::profile::name::ProfileName;
use crate::commands::recipe::run::limit_patterns::LimitKind;

#[cfg(test)]
thread_local! {
    /// Issue #3763: run by `note_limit_block` after its step 0 and before
    /// it takes the lock, so a test can change the rotate state in
    /// between. Unset outside the test that sets it.
    pub(in crate::commands::profile::rotate) static BEFORE_STORE:
        std::cell::Cell<Option<fn(&super::super::ledger::RotateState)>> =
        const { std::cell::Cell::new(None) };
}

/// Runs [`BEFORE_STORE`] when a test set it.
#[cfg(test)]
pub(super) fn before_store(rs: &super::super::ledger::RotateState) {
    if let Some(f) = BEFORE_STORE.with(std::cell::Cell::get) {
        f(rs);
    }
}

/// No login could be told for the attempt. Issue #3763: where the ledger's
/// root differs from the step's own, only the ledger's root is read, because
/// the record under the step's own root may name a stale login.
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

/// A `$HOME/.claude` step met a limit of `kind` and no login could be told
/// for its attempt, so nothing was blocked. On the step's stderr only
/// (issue #3763): the line names no login, and a run of failing steps must
/// not fill the rotate log, as with [`not_stored_line`].
pub fn note_no_login(kind: LimitKind) {
    stderr_line(&format!(
        "amplihack: {} not blocked on any login ({NO_LOGIN})",
        kind.noun()
    ));
}

/// A step met a usage limit whose kind could not be read, so nothing was
/// blocked. On the step's stderr only, as [`note_no_login`] (issue #3763).
pub fn note_no_kind() {
    stderr_line(&format!(
        "amplihack: usage limit not blocked on any login ({NO_KIND})"
    ));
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
