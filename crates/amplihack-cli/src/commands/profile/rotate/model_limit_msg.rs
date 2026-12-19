//! Issues #3537 and #3706: the lines about a limit a step met on one model,
//! such as the Fable limit, which writes a record and never a block.
//! Re-exported from `log::msg` through `overflow_msg`.
//!
//! Every line carries only closed-set words: the model's own noun
//! ([`LimitModel::noun`]), a parsed [`ProfileName`], a formatted time and,
//! for a line saying why nothing was recorded, one of the fixed reasons the
//! writer names. No limit-message text, no reset as read and no path can
//! reach the log through them.

use super::super::log::timestamp;
use crate::commands::profile::name::ProfileName;
use crate::commands::recipe::run::limit_patterns::LimitModel;

/// Issue #3706: a step met `model`'s limit on `name`, and the rotator now
/// counts the login as without room for that model until `until`. No block
/// is written: the login keeps its room for every other model.
pub fn step_model_limit(name: &ProfileName, model: LimitModel, until: i64) -> String {
    let m = model.noun();
    format!(
        "note: login {name} hit its {m} limit; no room for {m} until {} (not blocked)",
        timestamp(until)
    )
}

/// Issue #3994: a reading ended a step's block on `name` that stated the
/// step's `model`, and the rotator now counts the login as without room for
/// that model until `until`, the block's own end.
pub fn block_left_model_limit(name: &ProfileName, model: LimitModel, until: i64) -> String {
    let m = model.noun();
    format!(
        "note: step block on plan login {name} ended with room in both windows; the step ran on {m}, so no room for {m} until {} (not blocked)",
        timestamp(until)
    )
}

/// Issue #3706: the rotator applied a model record a step handed on.
pub fn handed_on_model_limit(name: &ProfileName, model: LimitModel, until: i64) -> String {
    let m = model.noun();
    format!(
        "note: login {name} hit its {m} limit; no room for {m} until {} (handed on by a step)",
        timestamp(until)
    )
}

/// Issue #3706: a step's limit on `model` that was not recorded for `name`,
/// and why: one of the writer's fixed reasons.
pub fn step_model_limit_not_recorded(name: &ProfileName, model: LimitModel, why: &str) -> String {
    format!(
        "note: login {name} {} limit not recorded ({why})",
        model.noun()
    )
}

/// Issue #3706: on the step's own stderr only, a model record it could not
/// store because the rotator held the lock, handed to the rotator to apply.
pub fn step_model_limit_handed_on(name: &ProfileName, model: LimitModel) -> String {
    format!(
        "amplihack: login {name} {} limit handed to the rotator (rotator busy)",
        model.noun()
    )
}

/// Issue #3706: on the step's own stderr only, a model limit met on a host
/// with no rotate ledger under the step's root. No path is named.
pub fn step_model_limit_no_ledger(name: &ProfileName, model: LimitModel) -> String {
    format!(
        "amplihack: login {name} {} limit not recorded (no rotate ledger)",
        model.noun()
    )
}

/// Issue #3706: on the step's own stderr only, a model limit a step met with
/// no profile root to record it under.
pub fn model_limit_no_root(model: LimitModel) -> String {
    format!(
        "amplihack: {} limit not recorded on any login (no profile root)",
        model.noun()
    )
}

/// Issue #3706: a model limit a step met with no login to name at all.
pub fn model_limit_no_login(model: LimitModel) -> String {
    format!(
        "note: {} limit recorded on no login (login unknown)",
        model.noun()
    )
}

/// Issue #3714: the end of a `reject: <name> reading unknown (<label>)` line
/// for a target whose reading carried records of a limit on one model:
/// `; no room for <model> until <time>` for each record, in the order given.
/// Empty when there are none.
pub fn no_room_records(records: &[(LimitModel, i64)]) -> String {
    records
        .iter()
        .map(|(m, until)| format!("; no room for {} until {}", m.noun(), timestamp(*until)))
        .collect()
}

/// Issue #3706: a record with no stated reset ended, because a reading of
/// its login taken after it was written shows a week for its model.
pub fn model_limit_week_seen(name: &ProfileName, model: LimitModel) -> String {
    let m = model.noun();
    format!("unrecord: {m} limit on {name} ended; a later reading shows its {m} week")
}

/// Issue #3768: a credit login's record ended, because a call naming its
/// model on that login was accepted.
pub fn model_limit_call_accepted(name: &ProfileName, model: LimitModel) -> String {
    let m = model.noun();
    format!("unrecord: {m} limit on credit login {name} ended; a call naming {m} was accepted")
}

/// Issue #3818: the tail of an entry-call line about the record a limit
/// answer gave: its end, or why none was written (one of the writer's fixed
/// reasons).
fn recorded(model: LimitModel, record: Result<i64, &str>) -> String {
    let m = model.noun();
    match record {
        Ok(until) => format!("no room for {m} until {}", timestamp(until)),
        Err(why) => format!("{m} limit not recorded ({why})"),
    }
}

/// Issue #3818: the entry call naming `model` on `name`, a target whose
/// reading has no week for the host's model, met a limit. The login is not
/// entered this cycle.
pub fn model_entry_refused(
    name: &ProfileName,
    model: LimitModel,
    record: Result<i64, &str>,
) -> String {
    format!(
        "model entry: login {name} not entered this cycle; a call naming {} met a limit; {}",
        model.noun(),
        recorded(model, record)
    )
}

/// Issue #3818: a credit login's entry call, which named `model`, met a
/// limit; the credit line says it is not entered, and this one gives the
/// record.
pub fn model_entry_recorded(
    name: &ProfileName,
    model: LimitModel,
    record: Result<i64, &str>,
) -> String {
    format!(
        "model entry: credit login {name}; a call naming {} met a limit; {}",
        model.noun(),
        recorded(model, record)
    )
}

/// Issue #3818: the entry call naming `model` on `name` failed or got no
/// answer, for `cause` (fixed words). Nothing is recorded and the move goes
/// ahead as it would have without the call.
pub fn model_entry_unchecked(name: &ProfileName, model: LimitModel, cause: &str) -> String {
    format!(
        "model entry: move onto login {name} goes ahead without a {} check; {cause}",
        model.noun()
    )
}
