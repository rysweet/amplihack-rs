//! Issue #3568: the accepted-call check, which ends a step's block on a
//! credit login before its stated reset once a call on that login is
//! accepted.
//!
//! A step's usage-limit message on the live credit login blocks it until the
//! reset the message stated (`step_block`), which for a weekly limit can be
//! days away. The cycle's probe of a credit login reads its windows and its
//! spend state only: it cannot tell a login that accepts calls from one that
//! declines every call, so it cannot end such a block early. A short-lived
//! notice would then keep a usable credit login out until the stated reset.
//!
//! So, once a cycle, while measuring and without the lock, the cycle makes
//! one short call on each credit login that has a standing block a step
//! wrote ([`for_cycle`]). A call that is accepted ends that block
//! ([`lift_accepted`]); anything else (a limit message, an error, a start
//! failure or the deadline) leaves it standing. No timer, interval or retry
//! is added: the check runs inside the cycle the rotator already runs, at
//! most once per login and cycle, and only while such a block stands. A
//! read-only cycle (`--dry-run`) makes no call.
//!
//! The call is made by [`check`] (`usage_cmd::call_accepted`), one
//! `claude -p` run with a fixed one-word prompt under that login, through
//! the probe's own spawn and deadline. A declined call is not expected to
//! be billed; an accepted one is billed once, a few tokens, and ends the
//! block, so no further call is made. Cycles that events start each make
//! their own call while the block stands. Tests install a stub
//! (`Ctx::call_check`).
//!
//! The decision ends the block on the ledger it loads
//! (`observe::decide_with`), and the cycle ends it again under the lock on
//! the ledger it saves, with one log line (`window_reset::lift_locked`).
//!
//! Issue #3627: the same check is made on a credit login before the cycle
//! moves to it (`credit_entry`). Here only an accepted call counts: a
//! spend-limit answer to a call made for a standing block leaves that block
//! as it is.

use super::super::cycle::Ctx;
use super::super::measure::timeout_quiet;
use super::super::observe::Snap;
use super::window_reset::{credit_logins, step_written};
use super::{OverflowBlock, SPEND_LIMIT, active_blocks};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::usage_cmd::{self, CallAnswer, CallFault};
use std::collections::BTreeMap;
use std::time::Duration;

/// The accepted-call check: what one call on the login showed (issue
/// #3627: accepted, a spend limit, or declined).
/// `live` says the login is the one in `~/.claude`, and the call runs for
/// `timeout` at most: the probe timeout ([`timeout_quiet`]), or less when
/// the caller has less time left (issue #3728, `fresh::post::test_call`).
pub(in crate::commands::profile::rotate) type CallCheckFn =
    fn(&Ctx, &ProfileName, bool, Duration) -> CallAnswer;

/// The production check: one short `claude -p` call under `name`'s login,
/// ended at `timeout`.
pub(in crate::commands::profile::rotate) fn check(
    ctx: &Ctx,
    name: &ProfileName,
    live: bool,
    timeout: Duration,
) -> CallAnswer {
    usage_cmd::call_accepted(&ctx.store, name, live, None, timeout)
}

/// What the cycle's calls on credit logins with a standing block showed:
/// the logins whose call was accepted, each with the time the call ended,
/// and the logins whose call got no answer, each with its cause.
#[derive(Debug, Default)]
pub(in crate::commands::profile::rotate) struct Calls {
    pub accepted: BTreeMap<ProfileName, i64>,
    pub unanswered: Vec<(ProfileName, CallFault)>,
    /// Issue #3768: the calls naming a model on a credit login with a
    /// standing credit record that were accepted (`model_check::for_cycle`).
    pub models: super::model_check::ModelCalls,
    /// Issue #3768: the calls naming a model that got no answer from the
    /// login, each with its cause, for one log line each
    /// (`model_check::not_ended`).
    pub model_unanswered: super::model_check::ModelUnanswered,
}

/// One call on each credit login of `snap` that has a standing block an
/// accepted call ends ([`call_lifts`]). The API-key profile is called only
/// for a block a step wrote. Nothing is called for a read-only cycle, with
/// no check installed, or when the ledger cannot be read.
///
/// A call that got no answer from the login is kept with its cause, for one
/// log line each ([`not_lifted`]), so that a fault on this host that keeps
/// every block standing is named in the rotate log. A declined call or a
/// spend-limit answer leaves its block standing, as expected, with no line.
pub(in crate::commands::profile::rotate) fn for_cycle(ctx: &Ctx, snap: &Snap) -> Calls {
    let (models, model_unanswered) = super::model_check::for_cycle(ctx, snap);
    let mut calls = Calls {
        models,
        model_unanswered,
        ..Calls::default()
    };
    let Some(call) = ctx.call_check.filter(|_| !ctx.read_only) else {
        return calls;
    };
    let Ok(Some(l)) = ctx.rs.load_ledger() else {
        return calls;
    };
    let blocks = active_blocks(&l, (ctx.now)());
    let live = snap.measured_live();
    let called = credit_logins(snap).into_iter().filter(|n| {
        blocks
            .get(n.as_str())
            .is_some_and(|b| step_written(b) || (call_lifts(b) && snap.platform() != Some(n)))
    });
    for n in called {
        if ctx.stopping() {
            break; // Issue #3782: no call is started once a stop is requested.
        }
        match call(ctx, &n, live == Some(&n), timeout_quiet()) {
            CallAnswer::Accepted => {
                calls.accepted.insert(n, (ctx.now)());
            }
            CallAnswer::Unanswered(fault) => calls.unanswered.push((n, fault)),
            CallAnswer::Declined | CallAnswer::SpendLimit { .. } => {}
        }
    }
    calls
}

/// The line for a call on `name`, made for its standing block, that got no
/// answer from the login. It names the cause, which is this host's or the
/// run's, and the block stands.
pub(in crate::commands::profile::rotate) fn not_lifted(
    name: &ProfileName,
    fault: CallFault,
) -> String {
    format!(
        "overflow: block on credit login {name} not lifted this cycle; no answer to a call on it: {}",
        fault.as_str()
    )
}

/// Issue #3627: whether an accepted call ends `b`: a block a step wrote, or a
/// spend-limit block with no kind, which a rotator before #3627 wrote from a
/// reading of a credit login (a full session window or a spend-limit phrase
/// on the usage page). A reading no longer writes such a block on a credit
/// login, and an accepted call shows that the login takes calls.
pub(in crate::commands::profile::rotate) fn call_lifts(b: &OverflowBlock) -> bool {
    step_written(b) || (b.reason == SPEND_LIMIT && b.kind.is_none())
}

/// Ends each standing block an accepted call ends ([`call_lifts`]) on one of
/// the credit logins `credit` whose call `accepted` records after the
/// block's `at`, at the cycle's clock `now`, as `window_reset::lift` ends a
/// block, and returns those logins. A block an earlier rule ended this cycle is skipped.
pub(in crate::commands::profile::rotate) fn lift_accepted(
    blocks: &mut BTreeMap<String, OverflowBlock>,
    accepted: &BTreeMap<ProfileName, i64>,
    credit: &[ProfileName],
    now: i64,
) -> Vec<ProfileName> {
    let mut ended = Vec::new();
    for (name, &at) in accepted {
        let Some(b) = blocks.get_mut(name.as_str()) else {
            continue;
        };
        if !credit.contains(name) || !call_lifts(b) || now >= b.until || b.at >= now || at <= b.at {
            continue;
        }
        b.until = at.min(now).max(b.at.saturating_add(1));
        ended.push(name.clone());
    }
    ended
}
