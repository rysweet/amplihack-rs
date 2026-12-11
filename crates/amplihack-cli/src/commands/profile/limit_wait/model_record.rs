//! Issue #3768: the two ends a credit login's one-model limit adds to its
//! wait, read from the record the step wrote in the rotate ledger.
//!
//! A step whose attempt started on a credit login and met a limit on one
//! model keeps the wait it had before: to the stated reset, or for
//! capacity. The step records the limit for the login and the model
//! (`rotate::step_block::note_credit_model_limit`), and the wait also
//! watches the rotate ledger for that record:
//!
//! - The wait ends `record ended` when a reading shows the record no longer
//!   standing, after an earlier reading showed it standing
//!   ([`ModelRecord::ended`]). The rotator ends it when a call naming the
//!   model is accepted, and drops it at its `until`. The step's own write
//!   is the first reading: when `note_credit_model_limit` left the record
//!   standing in the ledger, the wait starts as having seen it, so a record
//!   the rotator ends before the wait first reads the ledger still ends the
//!   wait. Otherwise (the record was handed on to the rotator, or not
//!   written) the first standing reading is the baseline, and a wait that
//!   never reads the record standing does not end here.
//! - For a `$HOME/.claude` step, a change of the live login, and room the
//!   rotator records, end the wait only when the login now live is not the
//!   recorded login and holds no standing record for the model
//!   ([`ModelRecord::live_is_free`]). A swap records both, and room on a
//!   login holding the record is not room for the model. A change to such a
//!   login is held back, and the wait keeps its baseline. The room gate
//!   every change passes still applies.
//! - That hold applies only while a rotator is rotating logins for the root
//!   ([`ModelRecord::holds_change`], `rotate::daemon::rotating`). The
//!   ledger's `live` is written by the rotator alone (a swap, or a hand
//!   change it records), so with no rotator running, or one auto-switch
//!   leaves idle, it can name a login `$HOME/.claude` no longer holds. A
//!   wait on such a host keeps the gate it had before #3768: a login change
//!   ends it when the room gate lets it, whatever records the ledger holds.
//!
//! A step under an inherited profile gets only the first end: the rotator
//! swaps no folder but `$HOME/.claude`. Nothing here sets a timer or polls.
//! A ledger that is missing or cannot be read is no reading. Times are the
//! real clock, which the ledger is written in.

use crate::commands::profile::fsx;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::daemon::rotating;
use crate::commands::profile::rotate::ledger::{RotateLedger, RotateState};
use crate::commands::recipe::run::limit_patterns::LimitModel;
use amplihack_utils::rotator_status::swap_record::rotate_dir;
use std::path::PathBuf;

/// The rotate ledger's file name, in the rotate directory.
const LEDGER_FILE: &str = "ledger.json";

/// The record for one credit login and one model, as the wait has read it.
#[derive(Clone)]
pub(crate) struct ModelRecord {
    root: PathBuf,
    login: ProfileName,
    model: LimitModel,
    seen: bool,
}

impl ModelRecord {
    /// The record for `login` and `model` in the rotate ledger under `root`.
    /// `written` is true when the step's own write left the record standing
    /// (`note_credit_model_limit`), which counts as a reading that showed it
    /// standing.
    pub(crate) fn new(root: PathBuf, login: ProfileName, model: LimitModel, written: bool) -> Self {
        Self {
            root,
            login,
            model,
            seen: written,
        }
    }

    /// The rotate ledger the record is read from, as `(directory, name)`,
    /// for the wait to watch.
    pub(super) fn ledger_file(&self) -> (PathBuf, &'static str) {
        (rotate_dir(&self.root), LEDGER_FILE)
    }

    fn load(&self) -> Option<RotateLedger> {
        RotateState::new(&self.root).load_ledger().ok().flatten()
    }

    /// Reads the ledger now: true when the record stood at an earlier
    /// reading and no longer does.
    pub(crate) fn ended(&mut self) -> bool {
        let Some(l) = self.load() else {
            return false;
        };
        self.read(&l, fsx::now())
    }

    /// One reading of the ledger `l`, taken at `now`.
    pub(super) fn read(&mut self, l: &RotateLedger, now: i64) -> bool {
        if stands(l, self.login.as_str(), self.model, now) {
            self.seen = true;
            return false;
        }
        self.seen
    }

    /// Whether the record holds back a change of the live login and the
    /// room the rotator records: a rotator is rotating logins for the root,
    /// so the ledger's `live` follows `$HOME/.claude`, and that live login is
    /// not free ([`Self::live_is_free`]). With no rotator rotating, false:
    /// the wait keeps the gate it had before #3768.
    pub(crate) fn holds_change(&self) -> bool {
        rotating(&self.root) && !self.live_is_free()
    }

    /// Whether a change of the live login may end the wait, as far as the
    /// record goes: the ledger names a live login that is not the recorded
    /// one and holds no standing record for the model. A ledger that cannot
    /// be read, or names no live login, holds the change back.
    pub(super) fn live_is_free(&self) -> bool {
        self.load()
            .is_some_and(|l| live_is_free(&l, &self.login, self.model, fsx::now()))
    }
}

/// Whether `l`'s live login is not `login` and holds no standing record for
/// `model` at `now`.
pub(super) fn live_is_free(
    l: &RotateLedger,
    login: &ProfileName,
    model: LimitModel,
    now: i64,
) -> bool {
    l.live
        .as_deref()
        .is_some_and(|live| live != login.as_str() && !stands(l, live, model, now))
}

/// Whether `l` holds a standing record for `login` and `model` at `now`, by
/// the rule the rotator's target choice uses.
fn stands(l: &RotateLedger, login: &str, model: LimitModel, now: i64) -> bool {
    l.model_limits
        .get(login, model)
        .is_some_and(|r| r.stands(model, now, &[]))
}

#[cfg(test)]
#[path = "tests_model_record.rs"]
mod tests_model_record;
