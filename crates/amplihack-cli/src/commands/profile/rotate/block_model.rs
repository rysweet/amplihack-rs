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

use super::super::ledger::model_limit::{self, ModelLimit};
use super::super::ledger::{RotateLedger, RotateState};
use super::super::step_block::handoff;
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
    let rec = ModelLimit {
        at,
        until,
        stated: true,
        credit: false,
    };
    if rec.valid() {
        handoff::hand_on_model(rs, login, model, rec);
    }
}

#[cfg(test)]
#[path = "tests_issue_3994_block_model.rs"]
mod tests;
