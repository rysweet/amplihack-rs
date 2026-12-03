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
//! the step's block on that login (`step_block::note_limit_block`), which
//! stands until a later call on it is accepted (`call_check::for_cycle`).
//!
//! When to move, and which login is next, are decided as before. A login
//! whose call was already accepted this cycle is not called again. No call
//! is made by a read-only cycle (`--dry-run`), without a check installed,
//! or for a move to a plan login. No call is made under the lock: when the
//! revalidation under the lock moves the target to a credit login that
//! was not accepted in this cycle, the cycle stays ([`hold`]).

use super::super::cycle::Ctx;
use super::super::decide::Decision;
use super::super::fresh::{self, Reread};
use super::super::log::Sink;
use super::super::observe::{Measurement, Snap, decide_with};
use super::super::step_block::{credit::is_credit_login, note_limit_block};
use crate::commands::profile::ProfileError;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::usage_cmd::CallAnswer;
use crate::commands::recipe::run::limit_patterns::LimitKind;

/// The credit login `m` moves to, when it has no accepted call this cycle.
fn unchecked<'a>(ctx: &Ctx, m: &'a Measurement) -> Option<&'a ProfileName> {
    let Decision::Swap { to, .. } = &m.decision else {
        return None;
    };
    let root = ctx.store.root();
    (!m.seen.extra.accepted.contains_key(to) && is_credit_login(root, Some(&ctx.home), to))
        .then_some(to)
}

/// The decision `m`, after the accepted-call check on each credit login it
/// would move to, with one line in `out` for each call not accepted.
/// Unchanged for a read-only cycle and without a check installed.
pub(in crate::commands::profile::rotate) fn check(
    ctx: &Ctx,
    snap: &Snap,
    mut m: Measurement,
    out: &mut Sink,
) -> Result<Measurement, ProfileError> {
    let Some(call) = ctx.call_check.filter(|_| !ctx.read_only) else {
        return Ok(m);
    };
    while let Some(to) = unchecked(ctx, &m).cloned() {
        let answer = call(ctx, &to, false);
        let t = (ctx.now)();
        if answer == CallAnswer::Accepted {
            m.seen.extra.accepted.insert(to, t);
            break;
        }
        out.emit(t, &not_entered(&to, answer));
        if let CallAnswer::SpendLimit { reset } = answer {
            note_limit_block(ctx.store.root(), &to, t, reset, LimitKind::Spend);
        }
        let Some((probe, probes)) = m.probed.clone() else {
            m.decision = Decision::Stay;
            break;
        };
        let mut extra = m.seen.extra.clone();
        extra.declined.insert(to);
        let lines = std::mem::take(&mut m.fresh_lines);
        let again = decide_with(ctx, snap, probe, probes, m.measured_at, &extra)?;
        m = fresh::gate(ctx, snap, again, Reread::Allowed)?;
        m.fresh_lines.splice(0..0, lines);
    }
    Ok(m)
}

/// The decision `m` reached under the lock, with a move to a credit login
/// that has no accepted call this cycle turned into a stay. Unchanged for a
/// read-only cycle and without a check installed.
pub(in crate::commands::profile::rotate) fn hold(
    ctx: &Ctx,
    mut m: Box<Measurement>,
) -> Box<Measurement> {
    if ctx.call_check.is_some() && !ctx.read_only && unchecked(ctx, &m).is_some() {
        m.decision = Decision::Stay;
        m.tag = None;
    }
    m
}

/// The line for a call on `name`, a credit login the cycle would move to,
/// that was not accepted.
fn not_entered(name: &ProfileName, answer: CallAnswer) -> String {
    let what = match answer {
        CallAnswer::SpendLimit { .. } => "answered with a spend limit",
        _ => "declined",
    };
    format!("overflow: credit login {name} not entered this cycle; a call on it was {what}")
}
