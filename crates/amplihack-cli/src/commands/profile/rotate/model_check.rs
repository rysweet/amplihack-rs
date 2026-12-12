//! Issue #3768: the model check, which ends a credit login's record of a
//! limit on one model once a call naming that model on the login is
//! accepted.
//!
//! A step whose attempt started on a credit login and met a limit naming one
//! model records it with `credit` set (`model_limit`). The record lasts until
//! the stated reset, which on a credit login can be a month away. Once a
//! cycle, while measuring and without the lock, the cycle makes one
//! accepted-call check naming the record's model on each credit login with a
//! standing credit record ([`for_cycle`]): `claude -p ... --model <model>`.
//! An accepted answer ends the record under the lock ([`end_accepted`]),
//! where `window_reset::lift_locked` ends blocks, with one log line. Any
//! other answer leaves it standing. A call that got no answer from the login
//! (no `claude`, the profile directory refused, the deadline reached) is
//! kept with its cause and written to the rotate log, one line per record
//! ([`not_ended`]), as `call_check::not_lifted` does for blocks, so that a
//! record held up by a fault on this host is told apart from a login that is
//! still limited. An accepted call that names no model
//! (`call_check`, `credit_entry`) never ends a record. No call is made by a
//! read-only cycle or without a check installed (`Ctx::model_check`), and,
//! as for blocks (`call_check::for_cycle`, issue #3782), no call is started
//! once a stop is requested (`Ctx::stopping`).
//!
//! The model is named as `claude --model` takes it, the noun in lower case
//! (`fable`, `opus`, `sonnet`). `tests_issue_3768_claude.rs` runs [`check`]
//! through `run_cycle` against a stand-in `claude` on `PATH` that accepts
//! only `--model fable`.

use super::super::cycle::Ctx;
use super::super::ledger::RotateLedger;
use super::super::log::{Sink, msg};
use super::super::measure::timeout_quiet;
use super::super::observe::Snap;
use super::window_reset::credit_logins;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::usage_cmd::{self, CallAnswer, CallFault};
use amplihack_utils::limit_model::LimitModel;
use std::collections::BTreeMap;
use std::time::Duration;

/// The model check: what one call naming `model` on the login showed.
/// `live` says the login is the one in `~/.claude`.
pub(in crate::commands::profile::rotate) type ModelCheckFn =
    fn(&Ctx, &ProfileName, bool, LimitModel, Duration) -> CallAnswer;

/// The calls naming a model that were accepted this cycle, by login and
/// model, with when each call ended.
pub(in crate::commands::profile::rotate) type ModelCalls = BTreeMap<(ProfileName, LimitModel), i64>;

/// The calls naming a model that got no answer from the login this cycle,
/// each with the login, the record's model and the cause.
pub(in crate::commands::profile::rotate) type ModelUnanswered =
    Vec<(ProfileName, LimitModel, CallFault)>;

/// The production check: one short `claude -p` call under `name`'s login,
/// with `--model` set to the model's noun in lower case, ended at `timeout`.
pub(in crate::commands::profile::rotate) fn check(
    ctx: &Ctx,
    name: &ProfileName,
    live: bool,
    model: LimitModel,
    timeout: Duration,
) -> CallAnswer {
    let model = model.noun().to_ascii_lowercase();
    usage_cmd::call_accepted(&ctx.store, name, live, Some(&model), timeout)
}

/// One call on each credit login of `snap` for each standing credit record
/// it holds, naming the record's model. Nothing is called for a read-only
/// cycle, with no check installed, or when the ledger cannot be read, and
/// no further call is started once a stop is requested (issue #3782).
///
/// Returns the accepted calls and the calls that got no answer, the latter
/// with their cause for one log line each ([`not_ended`]). A declined call
/// or a spend-limit answer leaves the record standing, as expected, with no
/// line.
pub(in crate::commands::profile::rotate) fn for_cycle(
    ctx: &Ctx,
    snap: &Snap,
) -> (ModelCalls, ModelUnanswered) {
    let mut calls = ModelCalls::new();
    let mut unanswered = ModelUnanswered::new();
    let Some(call) = ctx.model_check.filter(|_| !ctx.read_only) else {
        return (calls, unanswered);
    };
    let Ok(Some(l)) = ctx.rs.load_ledger() else {
        return (calls, unanswered);
    };
    let now = (ctx.now)();
    let live = snap.measured_live();
    for n in credit_logins(snap) {
        let models: Vec<LimitModel> = l
            .model_limits
            .of_login(n.as_str())
            .filter(|(_, rec)| rec.credit && rec.at <= now && now < rec.until)
            .map(|(m, _)| m)
            .collect();
        for model in models {
            if ctx.stopping() {
                // Issue #3782: no call is started once a stop is requested.
                return (calls, unanswered);
            }
            match call(ctx, &n, live == Some(&n), model, timeout_quiet()) {
                CallAnswer::Accepted => {
                    calls.insert((n.clone(), model), (ctx.now)());
                }
                CallAnswer::Unanswered(fault) => unanswered.push((n.clone(), model, fault)),
                CallAnswer::Declined | CallAnswer::SpendLimit { .. } => {}
            }
        }
    }
    (calls, unanswered)
}

/// The line for a call naming `model` on credit login `name`, made for its
/// standing credit record, that got no answer from the login. It names the
/// cause, which is this host's or the run's, and the record stands.
pub(in crate::commands::profile::rotate) fn not_ended(
    name: &ProfileName,
    model: LimitModel,
    fault: CallFault,
) -> String {
    let m = model.noun();
    format!(
        "model limit: {m} limit on credit login {name} not ended this cycle; no answer to a call naming {m}: {}",
        fault.as_str()
    )
}

/// Removes each standing credit record whose login and model `accepted`
/// records a call for, made after the record's `at`, and returns them.
pub(in crate::commands::profile::rotate) fn end_accepted(
    l: &mut RotateLedger,
    accepted: &ModelCalls,
    now: i64,
) -> Vec<(ProfileName, LimitModel)> {
    let mut ended = Vec::new();
    for ((name, model), &at) in accepted {
        let Some(rec) = l.model_limits.get(name.as_str(), *model) else {
            continue;
        };
        if !rec.credit || now >= rec.until || at <= rec.at {
            continue;
        }
        l.model_limits.remove(name.as_str(), *model);
        ended.push((name.clone(), *model));
    }
    ended
}

/// [`end_accepted`] under the cycle's lock, with one line on `out` for each
/// record ended. `true` when one was.
pub(in crate::commands::profile::rotate) fn end_locked(
    l: &mut RotateLedger,
    accepted: &ModelCalls,
    t: i64,
    out: &mut Sink,
) -> bool {
    let ended = end_accepted(l, accepted, t);
    for (name, model) in &ended {
        out.emit(t, &msg::model_limit_call_accepted(name, *model));
    }
    !ended.is_empty()
}

/// The ledger the decision reads, with each credit record `accepted` ends
/// removed ([`end_accepted`]) before the records are presented as spent
/// weeks. Nothing is saved: the cycle ends them again under the lock.
pub(in crate::commands::profile::rotate) fn load(
    ctx: &Ctx,
    accepted: &ModelCalls,
) -> Result<Option<RotateLedger>, crate::commands::profile::ProfileError> {
    let mut ledger = ctx.rs.load_ledger()?;
    if let Some(l) = ledger.as_mut() {
        end_accepted(l, accepted, (ctx.now)());
    }
    Ok(ledger)
}
