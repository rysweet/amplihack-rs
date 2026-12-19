//! The blocks a cycle ends under its lock, on the ledger it saves, with one
//! log line for each (moved from `window_reset.rs` for its line budget).

use super::super::super::cycle::Ctx;
use super::super::super::ledger::RotateLedger;
use super::super::super::log::{Sink, msg};
use super::super::super::observe::{Probes, Snap};
use super::super::prune_blocks;
use super::{credit_logins, lift, lift_contradicted, lift_plan, readings};
use crate::commands::profile::ProfileError;

/// The ledger a cycle saves, loaded under the lock at `t`, with every block
/// that the readings the cycle acts on (`probed`, measured from
/// `measured_at`, the live login's being `snap`'s) show has reset ended and
/// pruned, with each block whose login's call `extra.accepted` records
/// (issue #3568) and each credit record whose model call
/// `extra.model_accepted` records (issue #3768), and one log line for each. `true` when one was ended, so the
/// cycle saves the ledger before any swap.
pub(in crate::commands::profile::rotate) fn lift_locked(
    ctx: &Ctx,
    out: &mut Sink,
    snap: &Snap,
    probed: Option<&Probes>,
    extra: &super::super::super::decide::target_seen::Extra,
    measured_at: i64,
    t: i64,
) -> Result<(RotateLedger, bool), ProfileError> {
    let mut l = ctx.rs.load_ledger()?.unwrap_or_default();
    let (accepted, model_accepted) = (&extra.accepted, &extra.model_accepted);
    // Issue #3768: a credit record whose model call was accepted.
    let model_call = super::super::model_check::end_locked(&mut l, model_accepted, t, out);
    let Some((probe, probes)) = probed else {
        return Ok((l, model_call));
    };
    let live = snap.measured_live();
    let before = l.overflow_blocked.clone(); // Issue #3994.
    let ended = lift(
        &mut l.overflow_blocked,
        readings(live, probe, probes),
        measured_at,
        t,
    );
    for (name, limit) in &ended {
        out.emit(t, &msg::block_window_reset(name, limit));
    }
    let credit = credit_logins(snap);
    let read = readings(live, probe, probes);
    let live = l.live.clone().zip(l.since);
    let live = live.as_ref().map(|(n, at)| (n.as_str(), *at));
    let contra = lift_contradicted(&mut l.overflow_blocked, read, &credit, live, measured_at, t);
    for name in &contra {
        out.emit(t, &msg::block_contradicted(name));
    }
    // Issue #3537: a step's block on a plan login with room in both windows.
    let read = readings(snap.measured_live(), probe, probes);
    let plan = lift_plan(
        (&mut l.overflow_blocked, &l.model_limits),
        read,
        &credit,
        measured_at,
        t,
    );
    for name in &plan {
        out.emit(t, &msg::block_room_seen(name));
    }
    // Issue #3994: an ended step block that states a model leaves a record.
    let converted = super::super::block_model::convert(&mut l, &before, t);
    for (name, model, until) in &converted {
        out.emit(t, &msg::block_left_model_limit(name, *model, *until));
    }
    // Issue #3568: a step's block on a credit login whose call was accepted.
    let call =
        super::super::call_check::lift_accepted(&mut l.overflow_blocked, accepted, &credit, t);
    for name in &call {
        out.emit(t, &msg::block_call_accepted(name));
    }
    // Issue #3706: step records of a limit on one model that have ended.
    let read = readings(snap.measured_live(), probe, probes);
    let models = super::super::super::ledger::model_limit::prune(&mut l, read, t, out);
    if ended.is_empty()
        && contra.is_empty()
        && plan.is_empty()
        && call.is_empty()
        && !models
        && !model_call
        && converted.is_empty()
    {
        return Ok((l, false));
    }
    prune_blocks(&mut l, t);
    Ok((l, true))
}
