//! Issue #3994: a step's block that states a model leaves a record of a
//! limit on that model when a reading ends it.
//!
//! A session or weekly limit message names no model. When the step that met
//! it ran on one model, on a plan login, the limit may have been the login's
//! or only that model's, and the step cannot tell which. It writes its block
//! as before and states its model in it (`step_block::note_model_block`). A
//! later reading tells the two apart: when it shows both windows below 100%
//! (`window_reset::lift_plan`) or the block's window reset
//! (`window_reset::lift`), the block ends, and the limit, if it is still
//! there, was on the model. So the block leaves in its place the #3706 record
//! for that model on that login ([`convert`]), and the rotator then counts
//! the login as without room for the model only, as for a message that named
//! it.
//!
//! The record is `ModelLimit { at, until, stated: true, credit: false }`,
//! with the block's own `at` and its end before the reading ended it. That
//! end is already the stated reset held to the kind's window, so the record
//! never outlives the block, and a forged message holds the login no longer
//! than its block would have. It is inserted as a step's record is
//! (`model_limit::insert`): an existing record for the login and model is
//! kept as it is, and the cap applies. Nothing is written for a block whose
//! end is at or before the cycle's clock, for a model noun this binary does
//! not know, or for a record [`ModelLimit::valid`] refuses.
//!
//! The decision converts on the ledger it loads and presents the record in
//! the login's probe at once, so the same cycle decides on it; the cycle
//! converts again under the lock on the ledger it saves, with one line for
//! each record written.
//!
//! A step that finds the rotator holding the lock hands it the block
//! (`step_handoff`), and with it the record the block leaves ([`hand_on`]),
//! as a second hand-off: the hand-off format has no block that states a
//! model, and an earlier binary's rotator still applies the block. The
//! record has the block's own `at` and end, as [`record`] gives, so it never
//! outlives the block and changes nothing while the block stands.
//!
//! A step whose block finds one already standing on the login writes no
//! block, but keeps its model the same way, as that record, under the same
//! lock ([`on_stand`]). Otherwise the model would be lost when a reading
//! ends the standing block, and the same stop would leave a different
//! ledger depending only on whether the rotator held the lock. While that
//! record stands, a reading presents its model's week as full, so it does
//! not end the standing block either (`window_reset::figures` takes the
//! largest week); both end by time, as on the hand-off path.

use super::super::ledger::model_limit::{self, ModelLimit};
use super::super::ledger::{RotateLedger, RotateState};
use super::super::log::msg;
use super::super::step_block::{self, handoff};
use super::OverflowBlock;
use crate::commands::profile::name::ProfileName;
use amplihack_utils::limit_model::LimitModel;
use std::collections::BTreeMap;

/// The record a block `b` that stated a model leaves when a reading ends it
/// before `t`, with its model, or `None` when it leaves none.
pub(in crate::commands::profile::rotate) fn record(
    b: &OverflowBlock,
    t: i64,
) -> Option<(LimitModel, ModelLimit)> {
    let model = LimitModel::parse(b.model.as_deref()?)?;
    let rec = ModelLimit {
        at: b.at,
        until: b.until,
        stated: true,
        credit: false,
    };
    (t < b.until && rec.valid()).then_some((model, rec))
}

/// Writes, in `l`, the record each block in `before` (the blocks as they
/// stood before this cycle's readings ended some at `t`) leaves when it now
/// ends at or before `t` ([`record`]), and returns each login and model a
/// record was written for, with the record's end.
pub(in crate::commands::profile::rotate) fn convert(
    l: &mut RotateLedger,
    before: &BTreeMap<String, OverflowBlock>,
    t: i64,
) -> Vec<(ProfileName, LimitModel, i64)> {
    let mut wrote = Vec::new();
    for (name, old) in before {
        let ended = l.overflow_blocked.get(name).is_some_and(|b| b.until <= t);
        let Some((model, rec)) = record(old, t).filter(|_| ended && old.at < t) else {
            continue;
        };
        let Ok(login) = ProfileName::parse(name) else {
            continue;
        };
        if model_limit::insert(l, &login, model, rec, t) == Ok(true) {
            wrote.push((login, model, rec.until));
        }
    }
    wrote
}

/// The record a step's block `(at, until)` that stated a model leaves,
/// or `None` when [`ModelLimit::valid`] refuses it.
fn stated((at, until): (i64, i64)) -> Option<ModelLimit> {
    let rec = ModelLimit {
        at,
        until,
        stated: true,
        credit: false,
    };
    rec.valid().then_some(rec)
}

/// Writes, in `l` under the lock, and saves, the record of a limit on
/// `model` that a step's block `span` would have left, when that block was
/// not written because one already stands for `login` (`step_block::apply`).
/// Without it the model would be lost once a reading ends the standing
/// block, while the same stop handed to a busy rotator keeps it
/// ([`hand_on`]). The insert rules are a step's own (`model_limit::insert`);
/// `Ok(true)` wrote it, and `Ok(false)` kept one already held or met a
/// record `valid` refuses, and saved nothing.
pub(in crate::commands::profile::rotate) fn on_stand(
    rs: &RotateState,
    l: &mut RotateLedger,
    login: &ProfileName,
    span: (i64, i64),
    model: LimitModel,
) -> Result<bool, &'static str> {
    let Some(rec) = stated(span) else {
        return Ok(false);
    };
    if !model_limit::insert(l, login, model, rec, span.0)? {
        return Ok(false);
    }
    rs.save_ledger(l).map_err(|e| {
        eprintln!("amplihack: could not write the rotate ledger: {e}");
        step_block::NOT_WRITTEN
    })?;
    Ok(true)
}

/// The line for what [`on_stand`] did, after the lock is released: the
/// step's record line when it wrote one, the step's not-recorded line with
/// the fixed reason when it could not, nothing for a record already held.
pub(in crate::commands::profile::rotate) fn said_on_stand(
    rs: &RotateState,
    login: &ProfileName,
    (at, until): (i64, i64),
    model: LimitModel,
    kept: Result<bool, &'static str>,
) {
    let line = match kept {
        Ok(true) => msg::step_model_limit(login, model, until),
        Ok(false) => return,
        Err(why) => msg::step_model_limit_not_recorded(login, model, why),
    };
    step_block::report(rs, at, &line);
}

/// Hands the rotator the record of a limit on `model` that the block
/// `(at, until)` just handed on for `login` leaves when it ends. A hand-off
/// that cannot be written says so on stderr, and the block still stands.
pub(in crate::commands::profile::rotate) fn hand_on(
    rs: &RotateState,
    login: &ProfileName,
    at: i64,
    until: i64,
    model: LimitModel,
) {
    if let Some(rec) = stated((at, until)) {
        handoff::hand_on_model(rs, login, model, rec);
    }
}

#[cfg(test)]
#[path = "tests_issue_3994_block_model.rs"]
mod tests;
