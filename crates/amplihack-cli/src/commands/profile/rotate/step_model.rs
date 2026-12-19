//! Issue #3706: the record a step writes for a limit it met on one model,
//! such as the Fable limit, and the lines it gives when it writes none.
//! Wired from `step_block.rs`, which is at its line budget.
//!
//! A limit on one model is no event for the login (#3537): the login can
//! still serve every other model. It is still evidence that the login has
//! no room for that model, so the step records it in the rotate ledger's
//! `model_limits` (`ledger::model_limit`), in this order: the ledger exists,
//! the end is checked, the lock is waited for at most `CLEAR_LOCK_WAIT` and
//! the record is handed to the rotator when it is held, the ledger is
//! loaded, ended records are pruned, a record already held for the login
//! and model is kept as it is, the cap is met, the ledger is saved and the
//! line is logged outside the lock.
//!
//! The record ends at the reset the message stated, moved onto the real
//! clock by the caller, or seven days after the limit was met, whichever
//! comes first, whatever the message's kind. A message that states no reset
//! gives the seven days, and its record also ends once a reading of the
//! login shows a week for the model. A stated reset already passed or out
//! of the span the loader accepts writes nothing.
//!
//! Every path that records nothing gives one line naming the model: no
//! limit on one model is dropped in silence.

use super::super::control::CLEAR_LOCK_WAIT;
use super::super::ledger::model_limit::{self, MODEL_LIMIT_SECS, ModelLimit};
use super::super::ledger::{MAX_RECORD_SECS, RotateState};
use super::super::log::msg;
use super::attribution::LIVE_UNKNOWN;
use super::{ALREADY_PASSED, BUSY, NOT_WRITTEN, OUT_OF_RANGE, UNREADABLE, handoff, report};
use crate::commands::profile::auto_switch::kit::{State, exists};
use crate::commands::profile::name::ProfileName;
use crate::commands::recipe::run::limit_patterns::LimitModel;
use std::path::Path;

/// Issue #3817: a spend limit naming no model, met by a step on one model
/// on a plan login, is recorded here for the step's own model.
#[path = "step_spend_model.rs"]
pub mod spend;

/// Records a limit on `model` that a step met on `login` at `at` (the real
/// clock), until `until`, the reset the message stated moved onto the same
/// clock, or `None` when it stated none. One line on stderr and in the
/// rotate log either way. Never ends, delays or refuses the run.
pub fn note_model_limit(
    root: &Path,
    login: &ProfileName,
    at: i64,
    until: Option<i64>,
    model: LimitModel,
) {
    note(root, login, at, until, model, false);
}

/// Issue #3768: as [`note_model_limit`], for a step whose attempt started on
/// a credit login. The record is marked `credit` and ends at the reset the
/// message stated, within the span the loader accepts for a record, or seven
/// days after `at` when it stated none.
///
/// True when the call left a standing record for `login` and `model` in the
/// ledger: this call wrote it, or one already stood. The step's wait takes
/// that as its first reading of the record (`limit_wait::model_record`), so
/// a record the rotator ends before the wait first reads the ledger still
/// ends the wait. False when nothing was written, or the record was handed
/// on to the rotator, which writes it under its lock later.
pub fn note_credit_model_limit(
    root: &Path,
    login: &ProfileName,
    at: i64,
    until: Option<i64>,
    model: LimitModel,
) -> bool {
    note(root, login, at, until, model, true)
}

fn note(
    root: &Path,
    login: &ProfileName,
    at: i64,
    until: Option<i64>,
    model: LimitModel,
    credit: bool,
) -> bool {
    let rs = RotateState::new(root);
    // A host with no rotator: nothing reads a record and nothing is created.
    if !exists(&rs.ledger) {
        eprintln!("{}", msg::step_model_limit_no_ledger(login, model));
        return false;
    }
    let rec = match end(at, until, credit) {
        Ok(rec) => rec,
        Err(why) => {
            let line = msg::step_model_limit_not_recorded(login, model, why);
            report(&rs, at, &line);
            return false;
        }
    };
    match store(&rs, login, model, rec) {
        Ok(Stored::Written) => {
            report(&rs, at, &msg::step_model_limit(login, model, rec.until));
            true
        }
        // A record already held for the login and model is kept as it is,
        // so a run of steps on that model writes one line, not one each.
        Ok(Stored::Kept { stands, .. }) => stands,
        Ok(Stored::NoLedger) => false,
        Err(BUSY) if handoff::hand_on_model(&rs, login, model, rec) => {
            let line = msg::step_model_limit_handed_on(login, model);
            super::logged::stderr_only(&rs, at, &line, super::logged::print);
            false
        }
        Err(why) => {
            let line = msg::step_model_limit_not_recorded(login, model, why);
            report(&rs, at, &line);
            false
        }
    }
}

/// The record for a limit met at `at` that stated `until`, or the fixed
/// reason none is written. The stated reset must pass the order of
/// the span rule: one already reached is named apart, and one more than
/// [`MAX_RECORD_SECS`] after `at` is out of range. The end is then the
/// stated reset or seven days after `at`, whichever comes first. Issue
/// #3768: a credit login's record ends at the stated reset itself, as a
/// monthly credit limit would otherwise be cut short.
pub(super) fn end(at: i64, until: Option<i64>, credit: bool) -> Result<ModelLimit, &'static str> {
    let week = at.saturating_add(MODEL_LIMIT_SECS);
    let rec = match until {
        None => ModelLimit {
            at,
            until: week,
            stated: false,
            credit,
        },
        Some(reset) if reset <= at => return Err(ALREADY_PASSED),
        Some(reset) if !within_span(at, reset) => {
            return Err(OUT_OF_RANGE);
        }
        Some(reset) => ModelLimit {
            at,
            until: if credit { reset } else { reset.min(week) },
            stated: true,
            credit,
        },
    };
    if rec.valid() {
        Ok(rec)
    } else {
        Err(OUT_OF_RANGE)
    }
}

/// The span rule for a stated reset: recorded at a positive time, ending
/// after it, and within [`MAX_RECORD_SECS`] of it. An end that cannot be
/// computed counts as out of range.
fn within_span(at: i64, until: i64) -> bool {
    at > 0
        && at < until
        && at
            .checked_add(MAX_RECORD_SECS)
            .is_some_and(|max| until <= max)
}

/// Issue #3818: the record for a limit answer to the rotator's own entry
/// call naming `model` on `login`, at `at`, with the reset the answer
/// stated. It is never a credit record (issue #3824). A stated reset that
/// has already passed or is out of range is treated as unstated, so the
/// record ends seven days after `at` (issue #3828). Written as a step's is
/// ([`end`], [`store`]: the span, the lock, the prune, the record already
/// held and the cap), and handed on
/// (`handoff::hand_on_model`) when the lock is busy or before the first
/// ledger exists, so the next cycle writes it under its lock. No line is
/// written here: the cycle gives its own. `Ok` holds the end of the record
/// that stands or will stand for the login and model; `Err` one of the
/// fixed reasons nothing was written.
pub(in super::super) fn entry_record(
    rs: &RotateState,
    login: &ProfileName,
    at: i64,
    reset: Option<i64>,
    model: LimitModel,
) -> Result<i64, &'static str> {
    let rec = match end(at, reset, false) {
        Err(ALREADY_PASSED | OUT_OF_RANGE) => end(at, None, false),
        r => r,
    }?;
    let hand_on = || {
        if handoff::hand_on_model(rs, login, model, rec) {
            Ok(rec.until)
        } else {
            Err(NOT_WRITTEN)
        }
    };
    if !exists(&rs.ledger) {
        return hand_on();
    }
    match store(rs, login, model, rec) {
        Ok(Stored::Written) => Ok(rec.until),
        Ok(Stored::Kept { until, .. }) => Ok(until),
        Ok(Stored::NoLedger) | Err(BUSY) => hand_on(),
        Err(why) => Err(why),
    }
}

/// What [`store`] found under the lock.
enum Stored {
    /// The record was inserted and the ledger saved.
    Written,
    /// A record was already held for the login and model and was kept;
    /// `stands` says whether it stood at the new record's `at`, and `until`
    /// is when it ends.
    Kept { stands: bool, until: i64 },
    /// The ledger was gone by the time the lock was held.
    NoLedger,
}

/// The lock, the load, the insert rules and the save. `Err(why)` is one of
/// the fixed reasons. The lock is released before this returns.
fn store(
    rs: &RotateState,
    login: &ProfileName,
    model: LimitModel,
    rec: ModelLimit,
) -> Result<Stored, &'static str> {
    let state = State::new(&rs.root).map_err(|e| {
        eprintln!("amplihack: could not open the rotate state: {e}");
        NOT_WRITTEN
    })?;
    let _lock = match state.try_lock(CLEAR_LOCK_WAIT) {
        Ok(Some(lock)) => lock,
        Ok(None) => return Err(BUSY),
        Err(e) => {
            eprintln!("amplihack: could not take the rotate state lock: {e}");
            return Err(NOT_WRITTEN);
        }
    };
    let mut l = match rs.load_ledger() {
        Ok(Some(l)) => l,
        Ok(None) => return Ok(Stored::NoLedger),
        Err(e) => {
            eprintln!("amplihack: could not read the rotate ledger: {e}");
            return Err(UNREADABLE);
        }
    };
    if !model_limit::insert(&mut l, login, model, rec, rec.at)? {
        let held = l.model_limits.get(login.as_str(), model);
        let stands = held.is_some_and(|r| r.stands(model, rec.at, &[]));
        let until = held.map_or(rec.until, |r| r.until);
        return Ok(Stored::Kept { stands, until });
    }
    rs.save_ledger(&l).map_err(|e| {
        eprintln!("amplihack: could not write the rotate ledger: {e}");
        NOT_WRITTEN
    })?;
    Ok(Stored::Written)
}

/// A line on stderr, and in the rotate log when the rotator's ledger exists
/// under `root`: a step never creates the rotator's state.
fn said(root: &Path, at: i64, line: &str) {
    let rs = RotateState::new(root);
    if exists(&rs.ledger) {
        report(&rs, at, line);
    } else {
        eprintln!("{line}");
    }
}

/// A limit on `model` whose login cannot be told: `began` is
/// the login the attempt was launched on, named so the line says which step
/// it was. Nothing is recorded.
pub fn note_unattributed_model(root: &Path, began: &ProfileName, at: i64, model: LimitModel) {
    let line = msg::step_model_limit_not_recorded(began, model, LIVE_UNKNOWN);
    said(root, at, &line);
}

/// A limit on `model` with no login to name at all. Nothing is recorded.
/// Issue #3763: on the step's stderr only, as `note_no_login`: the line
/// names no login, and a run of failing steps must not fill the rotate log.
pub fn note_model_no_login(model: LimitModel) {
    super::no_login::stderr_line(&msg::model_limit_no_login(model));
}

/// On the step's own stderr only, a limit on `model` with no profile root to
/// record it under, as for a `$CLAUDE_CONFIG_DIR` step. No path is named.
pub fn no_store_model_line(model: LimitModel) -> String {
    msg::model_limit_no_root(model)
}
