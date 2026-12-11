//! Issue #3763: a test-only hook in [`super::note_limit_block`], so a test
//! can change the rotate state between the step's existence check and its
//! lock. Compiled only under test. Wired from `step_block.rs`.

use super::super::ledger::RotateState;
use std::cell::Cell;

thread_local! {
    /// Run by `note_limit_block` after its step 0 and before it takes the
    /// lock. Unset outside the test that sets it.
    pub(in crate::commands::profile::rotate) static BEFORE_STORE:
        Cell<Option<fn(&RotateState)>> = const { Cell::new(None) };
}

/// Runs [`BEFORE_STORE`] when a test set it.
pub(super) fn before_store(rs: &RotateState) {
    if let Some(f) = BEFORE_STORE.with(Cell::get) {
        f(rs);
    }
}
