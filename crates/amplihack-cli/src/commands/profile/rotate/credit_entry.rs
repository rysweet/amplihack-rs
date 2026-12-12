//! Issue #3627: a credit login is entered only after a call on it is
//! accepted.
//!
//! The cycle's probe of a credit login reads its windows and its spend
//! state, and it cannot see a spend limit that declines every call. So,
//! once the decision is to move to a credit login (an entry of the
//! `overflow=` order that is not the API-key profile), the cycle makes the
//! accepted-call check (`call_check::check`) on that login before it takes
//! the lock ([`check`]). When the call is accepted, the move goes ahead.
//! Otherwise the login is added to the cycle's `Extra::declined`, which the
//! decision counts as a login without room, and the cycle decides again on
//! the same readings, with the freshness gate. Each login is called at most
//! once in a cycle, so this ends at an accepted login, a move to a plan
//! login, or no move. A call that answers with a spend limit also writes
//! the step's block on that login (`step_block::handoff::entry_block`), which
//! stands until a later call on it is accepted (`call_check::for_cycle`).
//!
//! When to move, and which login is next, are decided as before. A login
//! whose call was already accepted this cycle is not called again. No call
//! is made by a read-only cycle (`--dry-run`), without a check installed,
//! or for a move to a plan login. No call is made under the lock: when the
//! revalidation under the lock moves the target to a credit login that
//! was not accepted in this cycle, the cycle stays ([`hold`]).
//!
//! Which logins are credit logins is read from the snapshot the decision
//! used (`Snap::decision_overflow`), by the decision's own test: an entry
//! whose tier is not the API key's. The settings are not read again here,
//! so a settings file that turns unreadable during the cycle cannot let a
//! move onto a credit login skip its call.
//!
//! A call that got no answer from the login, because `claude` is missing,
//! the profile directory was refused, the run could not start or be read,
//! or it reached the deadline, keeps the login out like a declined call,
//! and its line names that cause rather than the login (`CallFault`).
//!
//! Each decision after a call not accepted starts without
//! `Extra::model_avoided` and goes through `model_avoid::check` again, so a
//! login passed over for a model record (issue #3768) becomes the target
//! once no other usable credit login is left.
//!
//! Issue #3782: no call is started once a stop is requested, and the answer
//! to a call the stop cut short, `Cancelled` or any other, is dropped: no
//! line, no block and no new decision. The decision is returned as it
//! stands, and the stop check that follows in `run_cycle` ends the cycle.

use super::super::cycle::Ctx;
use super::super::decide::Decision;
use super::super::fresh::{self, Reread};
use super::super::log::Sink;
use super::super::measure::timeout_quiet;
use super::super::observe::{Measurement, Snap, decide_with};
use super::super::step_block::handoff;
use crate::commands::profile::ProfileError;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::usage_cmd::CallAnswer;

/// The credit login `m` moves to, when it has no accepted call this cycle.
/// A credit login is an entry of `snap`'s decision order whose tier is not
/// the API key's, as `decide_with` counts it.
fn unchecked<'a>(snap: &Snap, m: &'a Measurement) -> Option<&'a ProfileName> {
    super::model_avoid::credit_move(snap, m).filter(|to| !m.seen.extra.accepted.contains_key(*to))
}

/// The decision `m`, after the accepted-call check on each credit login it
/// would move to, with one line in `out` for each call not accepted.
/// Unchanged for a read-only cycle and without a check installed.
pub(in crate::commands::profile::rotate) fn check(
    ctx: &Ctx,
    snap: &Snap,
    m: Measurement,
    out: &mut Sink,
) -> Result<Measurement, ProfileError> {
    let mut m = super::model_avoid::check(ctx, snap, m)?; // Issue #3768.
    let Some(call) = ctx.call_check.filter(|_| !ctx.read_only) else {
        return Ok(m);
    };
    while let Some(to) = unchecked(snap, &m).cloned() {
        if ctx.stopping() {
            break;
        }
        let answer = call(ctx, &to, false, timeout_quiet());
        if ctx.stopping() {
            break;
        }
        let t = (ctx.now)();
        if answer == CallAnswer::Accepted {
            m.seen.extra.accepted.insert(to, t);
            break;
        }
        out.emit(t, &not_entered(&to, answer));
        if let CallAnswer::SpendLimit { reset } = answer {
            handoff::entry_block(&ctx.rs, &to, t, reset);
        }
        let Some((probe, probes)) = m.probed.clone() else {
            m.decision = Decision::Stay;
            break;
        };
        let mut extra = m.seen.extra.clone();
        extra.declined.insert(to);
        // Issue #3768: a login passed over for its model record is passed
        // over only while another usable credit login has none. The decline
        // may have removed the last such login, so the set is dropped and
        // `model_avoid::check` decides it again with the declines counted.
        extra.model_avoided.clear();
        let lines = std::mem::take(&mut m.fresh_lines);
        let again = decide_with(ctx, snap, probe, probes, m.measured_at, &extra)?;
        let again = fresh::gate(ctx, snap, again, Reread::Allowed)?;
        m = super::model_avoid::check(ctx, snap, again)?;
        m.fresh_lines.splice(0..0, lines);
    }
    Ok(m)
}

/// The decision `m` reached under the lock on the snapshot `snap`, with a
/// move to a credit login that has no accepted call this cycle turned into
/// a stay. Unchanged for a read-only cycle and without a check installed.
pub(in crate::commands::profile::rotate) fn hold(
    ctx: &Ctx,
    snap: &Snap,
    mut m: Box<Measurement>,
) -> Box<Measurement> {
    if ctx.call_check.is_some() && !ctx.read_only && unchecked(snap, &m).is_some() {
        m.decision = Decision::Stay;
        m.tag = None;
    }
    m
}

/// The line for a call on `name`, a credit login the cycle would move to,
/// that was not accepted. A call that got no answer names its cause, which
/// is this host's or the run's, not the login's.
pub(in crate::commands::profile::rotate) fn not_entered(
    name: &ProfileName,
    answer: CallAnswer,
) -> String {
    let head = format!("overflow: credit login {name} not entered this cycle;");
    match answer {
        CallAnswer::SpendLimit { .. } => {
            format!("{head} a call on it was answered with a spend limit")
        }
        CallAnswer::Unanswered(fault) => {
            format!("{head} no answer to a call on it: {}", fault.as_str())
        }
        CallAnswer::Declined | CallAnswer::Accepted => {
            format!("{head} a call on it was declined")
        }
    }
}
