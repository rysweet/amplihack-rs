//! Issue #2909: what a cycle began with in the ledger, kept so the watch
//! loop can tell when the ledger now says something that cycle did not act
//! on. A file of its own so `wake.rs` stays within its line budget.
//!
//! Issue #3706: a step's record of a limit on one model is the one thing
//! compared, so a new or removed record wakes the watch. It adds no
//! deadline: a record's end is read when a cycle reads it. Issue #3997: a
//! limit on a whole login is a hand-off, which `wake.rs` watches directly,
//! and is never in the ledger.

use super::super::super::ledger::RotateLedger;
use super::super::super::ledger::model_limit::ModelLimits;

/// The model records the ledger holds, as a cycle could have read them.
///
/// A ledger write starts a cycle only when the records it leaves in force
/// differ from the ones the last cycle began with, so the rotator's own
/// saves, which keep them as they were, start nothing.
///
/// A step stores its record under the rotate lock, and a cycle holds that
/// lock only from revalidation to its last save, not while it measures. A
/// record written while a cycle measures is therefore kept by that cycle's
/// own save, but the cycle decided without it. Comparing with the records
/// the cycle began with, not with the ones it saved, catches it.
pub struct Records {
    models: ModelLimits,
}

impl Records {
    pub fn of(l: &RotateLedger) -> Self {
        Self {
            models: l.model_limits.clone(),
        }
    }

    /// Whether the model records in force at `now` differ between the two.
    /// One that ended in between is out of both, so its removal is not a
    /// change.
    pub fn differ_at(&self, other: &Self, now: i64) -> bool {
        self.models.in_force(now) != other.models.in_force(now)
    }
}
