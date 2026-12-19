//! Issue #3768: a credit login's record of a limit on one model ends once a
//! call naming that model on the login is accepted, and only then.
//!
//! The real `run_cycle` runs on the #3504 cycle fixture: a private HOME and
//! profile root under the test's temporary folder, with the credit logins
//! `first-credits` (tier 1, live) and `team-credits` (tier 2). The usage
//! source is a stand-in (`Ctx.measure`) that hands fixed readings to the
//! real decision with the calls the cycle made, as `event_decide` gathers
//! them. The model check is a stub (`Ctx.model_check`) that answers by
//! model and keeps the calls it was asked to make. No `claude` starts and
//! no request is made. The tests assert on the records in the ledger, the
//! hand-offs and the stub's calls.
//! The test of a call that gets no answer runs the real measure step instead,
//! with the test guard refusing every request, so that the lines
//! `event_decide` adds reach the rotate log, and asserts on that log.

use super::super::cycle::{Ctx, CycleOutcome, Mode, run_cycle};
use super::super::decide::target_seen::Extra;
use super::super::decide::{Probed, Reading};
use super::super::ledger::model_limit::{self, ModelLimit};
use super::super::observe::{Measurement, Snap, decide_with, live_name};
use super::super::spend_blocks::model_check;
use super::super::step_block::{handoff, note_limit};
use super::super::tests_issue_1804_cycle::{CREDITS, Fx, n};
use super::tests_issue_3504_cycle::{TIER1, probed, tier1_live};
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::now;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::usage_cmd::{CallAnswer, CallFault, ENV_CREDENTIAL_VARS};
use crate::commands::recipe::run::limit_patterns::LimitKind;
use crate::test_support::{EnvGuard, env_lock};
use amplihack_utils::limit_model::LimitModel;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const DAY: i64 = 86_400;

/// The model the stub accepts a call for; every other call is declined.
static ACCEPTS: Mutex<Option<LimitModel>> = Mutex::new(None);
/// The calls the model check was asked to make.
static MODEL_CALLS: Mutex<Vec<(ProfileName, LimitModel)>> = Mutex::new(Vec::new());
/// When set, every call the stub is asked to make gets no answer, for this
/// cause.
static FAULT: Mutex<Option<CallFault>> = Mutex::new(None);

fn model_stub(_: &Ctx, who: &ProfileName, _: bool, model: LimitModel, _: Duration) -> CallAnswer {
    MODEL_CALLS.lock().unwrap().push((who.clone(), model));
    if let Some(fault) = *FAULT.lock().unwrap() {
        CallAnswer::Unanswered(fault)
    } else if *ACCEPTS.lock().unwrap() == Some(model) {
        CallAnswer::Accepted
    } else {
        CallAnswer::Declined
    }
}

fn model_calls() -> Vec<(ProfileName, LimitModel)> {
    std::mem::take(&mut *MODEL_CALLS.lock().unwrap())
}

/// Both logins with room: the cycle stays on tier 1. The decision gets the
/// cycle's calls as `event_decide` passes them.
pub(super) fn both_room(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    let room = || {
        let reading = Reading::Measured {
            session: 20.0,
            week: 40.0,
        };
        probed(reading, 20.0, 40.0)
    };
    let live: Probed = room();
    let others = snap
        .candidates
        .iter()
        .map(|c| (c.clone(), room()))
        .collect();
    let (models, _) = model_check::for_cycle(ctx, snap);
    let extra = Extra {
        model_accepted: models,
        limited: ctx.limited.clone(),
        ..Extra::default()
    };
    assert!(live_name(&snap.live).is_some());
    decide_with(ctx, snap, live, others, now(), &extra)
}

pub(super) fn private_env(f: &Fx, c: &Ctx) -> EnvGuard {
    let mut g = EnvGuard::set([
        ("HOME", c.home.to_str().unwrap()),
        ("AMPLIHACK_CLAUDE_PROFILE_ROOT", f.root.to_str().unwrap()),
    ]);
    for var in ["AMPLIHACK_HOME", "CODEX_HOME", "CLAUDE_CONFIG_DIR"] {
        g.clear(var);
    }
    for var in ENV_CREDENTIAL_VARS {
        g.clear(var);
    }
    g
}

fn start(accepts: Option<LimitModel>) -> (Fx, Ctx) {
    let (f, mut c) = tier1_live(&format!("{TIER1}:1,{CREDITS}:2"));
    c.model_check = Some(model_stub);
    *ACCEPTS.lock().unwrap() = accepts;
    *FAULT.lock().unwrap() = None;
    model_calls();
    (f, c)
}

/// Writes a record for `who` and `model`, met ten minutes ago and ending in
/// twenty days, as a step on that login left it.
pub(super) fn record(f: &Fx, who: &str, model: LimitModel, credit: bool) {
    let mut l = f.rs.load_ledger().unwrap().unwrap_or_default();
    let t = now() - 600;
    let until = if credit { t + 20 * DAY } else { t + 5 * DAY };
    let rec = ModelLimit {
        at: t,
        until,
        stated: true,
        credit,
    };
    assert!(model_limit::insert(&mut l, &n(who), model, rec, t).unwrap());
    f.rs.save_ledger(&l).unwrap();
}

pub(super) fn stands(f: &Fx, who: &str, model: LimitModel) -> bool {
    let l = f.rs.load_ledger().unwrap().unwrap();
    l.model_limits
        .get(who, model)
        .is_some_and(|r| now() < r.until)
}

pub(super) fn cycle(c: &mut Ctx) -> CycleOutcome {
    c.measure = Some(both_room);
    run_cycle(c, Mode::Watch).unwrap()
}

#[test]
fn an_accepted_call_naming_the_model_ends_the_credit_record() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start(Some(LimitModel::Fable));
    let _env = private_env(&f, &c);
    record(&f, CREDITS, LimitModel::Fable, true);
    cycle(&mut c);
    assert_eq!(model_calls(), vec![(n(CREDITS), LimitModel::Fable)]);
    assert!(!stands(&f, CREDITS, LimitModel::Fable));
    assert!(handoff::pending(&f.rs).is_empty(), "nothing is handed on");
}

#[test]
fn a_declined_call_naming_the_model_leaves_the_credit_record_standing() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start(Some(LimitModel::Opus));
    let _env = private_env(&f, &c);
    record(&f, TIER1, LimitModel::Fable, true);
    cycle(&mut c);
    assert_eq!(model_calls(), vec![(n(TIER1), LimitModel::Fable)]);
    assert!(stands(&f, TIER1, LimitModel::Fable));
    // The next cycle calls again, once.
    cycle(&mut c);
    assert_eq!(model_calls(), vec![(n(TIER1), LimitModel::Fable)]);
    assert!(stands(&f, TIER1, LimitModel::Fable));
}

/// Issue #3997: a limit naming no model is a one-time event for the cycle
/// that reads it; it neither ends nor writes a model record.
#[test]
fn a_limit_event_naming_no_model_leaves_the_credit_record_standing() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start(None);
    let _env = private_env(&f, &c);
    c.model_check = None;
    record(&f, CREDITS, LimitModel::Fable, true);
    note_limit(&f.root, &n(CREDITS), now() - 120, None, LimitKind::Spend);
    assert_eq!(handoff::pending(&f.rs).len(), 1);
    let before = f.rs.load_ledger().unwrap().unwrap().model_limits;
    cycle(&mut c);
    assert!(handoff::pending(&f.rs).is_empty(), "read once and removed");
    assert!(stands(&f, CREDITS, LimitModel::Fable));
    assert_eq!(f.rs.load_ledger().unwrap().unwrap().model_limits, before);
}

#[test]
fn a_plan_record_gets_no_model_call() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start(Some(LimitModel::Fable));
    let _env = private_env(&f, &c);
    record(&f, CREDITS, LimitModel::Fable, false);
    cycle(&mut c);
    assert!(model_calls().is_empty());
    assert!(stands(&f, CREDITS, LimitModel::Fable));
}

#[test]
fn a_dry_run_makes_no_model_call() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start(Some(LimitModel::Fable));
    let _env = private_env(&f, &c);
    record(&f, CREDITS, LimitModel::Fable, true);
    c.measure = Some(both_room);
    run_cycle(&mut c, Mode::DryRun).unwrap();
    assert!(model_calls().is_empty());
    assert!(stands(&f, CREDITS, LimitModel::Fable));
}

#[test]
fn a_model_call_that_gets_no_answer_is_logged_and_the_credit_record_stands() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let faults = [
        CallFault::NoClaude,
        CallFault::ProfileRefused,
        CallFault::StartFailed,
        CallFault::Deadline,
    ];
    let unanswered = faults.map(|f| (Some(f), Some(f)));
    // A declined call is the login's own answer: the record stands, no line.
    let answered = [(None, None)];
    for (fault, want) in unanswered.into_iter().chain(answered) {
        let (f, mut c) = start(Some(LimitModel::Opus));
        *FAULT.lock().unwrap() = fault;
        let mut env = private_env(&f, &c);
        // The real measure step reads usage directly, which never starts
        // `claude`, and the test guard refuses every request it would make.
        env.assign("AMPLIHACK_PROFILE_USAGE_PROBE", "direct");
        env.assign("AMPLIHACK_TEST_HOME_GUARD", "1");
        env.clear("AMPLIHACK_PROFILE_USAGE_API_BASE");
        env.clear("AMPLIHACK_PROFILE_USAGE_TOKEN_URL");
        record(&f, CREDITS, LimitModel::Fable, true);
        c.measure = None;
        run_cycle(&mut c, Mode::Watch).unwrap();
        assert_eq!(
            model_calls(),
            vec![(n(CREDITS), LimitModel::Fable)],
            "{fault:?}: one call for the record"
        );
        assert!(
            stands(&f, CREDITS, LimitModel::Fable),
            "{fault:?}: the record stands"
        );
        let logged = f.logged();
        for each in faults {
            let line = model_check::not_ended(&n(CREDITS), LimitModel::Fable, each);
            let times = logged.iter().filter(|l| **l == line).count();
            let expected = usize::from(want == Some(each));
            assert_eq!(times, expected, "{fault:?}: the line for {each:?}");
        }
    }
    *FAULT.lock().unwrap() = None;
}

/// The measure stand-in for a stop requested before the model checks: it
/// raises the stop, then measures as [`both_room`] does.
fn stop_then_room(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    ctx.stop.as_ref().unwrap().store(true, Ordering::Relaxed);
    both_room(ctx, snap)
}

/// The model check for a stop requested while a call ran: it keeps the call
/// and raises the stop, and the call is cancelled.
fn stop_during_call(
    ctx: &Ctx,
    who: &ProfileName,
    _: bool,
    model: LimitModel,
    _: Duration,
) -> CallAnswer {
    MODEL_CALLS.lock().unwrap().push((who.clone(), model));
    ctx.stop.as_ref().unwrap().store(true, Ordering::Relaxed);
    CallAnswer::Unanswered(CallFault::Deadline)
}

/// Issue #3782: once a stop is requested, no model call is started, and the
/// credit record stands.
#[test]
fn a_stop_requested_before_the_model_checks_starts_no_model_call() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start(Some(LimitModel::Fable));
    let _env = private_env(&f, &c);
    record(&f, CREDITS, LimitModel::Fable, true);
    c.stop = Some(Arc::new(AtomicBool::new(false)));
    c.measure = Some(stop_then_room);
    run_cycle(&mut c, Mode::Watch).unwrap();
    assert!(model_calls().is_empty(), "no model call after the stop");
    assert!(stands(&f, CREDITS, LimitModel::Fable));
}

/// Issue #3782: a stop requested during the first of two model calls on a
/// credit login starts no second call.
#[test]
fn a_stop_requested_during_a_model_call_starts_no_further_model_call() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start(None);
    let _env = private_env(&f, &c);
    c.model_check = Some(stop_during_call);
    record(&f, CREDITS, LimitModel::Fable, true);
    record(&f, CREDITS, LimitModel::Opus, true);
    record(&f, TIER1, LimitModel::Fable, true);
    c.stop = Some(Arc::new(AtomicBool::new(false)));
    c.measure = Some(both_room);
    run_cycle(&mut c, Mode::Watch).unwrap();
    assert_eq!(model_calls().len(), 1, "no call is started after the stop");
    assert!(stands(&f, CREDITS, LimitModel::Fable));
    assert!(stands(&f, CREDITS, LimitModel::Opus));
    assert!(stands(&f, TIER1, LimitModel::Fable));
}
