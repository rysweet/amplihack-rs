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
//! login, or no move. Issue #3997: a declined call keeps the login out for
//! this cycle only and is stored nowhere; the next cycle that would move to
//! it calls it again.
//!
//! The cost of storing nothing: while every plan login is full and a credit
//! login's calls are declined, every cycle makes one real `claude` call on
//! that login, and nothing but the watch interval spaces those calls. With a
//! plan reset four hours away that is about 24 calls at the default
//! `--interval` of 600 s, and about 960 at 15 s. No pointer is written or
//! cleared in turn, and the calls stop once a plan login has room or the
//! credit login's call is accepted. Issue #3997 forbids an interval probe;
//! whether this per-cycle check counts as one is an open decision for the
//! maintainer, recorded in the changelog entry for #3997.
//!
//! Issue #3997 (R5): the same check comes before a move onto the credit
//! fallback for want of plan room (`Reason::CreditFallback`), and before an
//! ALERT cycle points new launches at a credit login (`credit_pointer`,
//! `Seen::credit_pointable`). The pointer is written only for a login whose
//! call was accepted in this cycle; a declined login is passed over like a
//! declined move, and a pointer the rotator holds on it is cleared.
//!
//! Issue #3997: the same check comes before a move onto the API-key
//! profile. Its login check (`key_check::reachable`) shows only that a key
//! is set, and nothing the cycle reads shows that the key is exhausted. So
//! the cycle after a key error, with no plan login that has room, would
//! move onto the key again, and a step released onto it would meet the
//! error again: two moves of `~/.claude` and one failed call per released
//! step in every pair of cycles. With the check, a key whose call is not
//! accepted stays out on that cycle too, with an `overflow: API-key profile
//! <name> not entered this cycle; ...` line. The call runs with `~/.claude`
//! (no `CLAUDE_CONFIG_DIR`), so it uses the key in `~/.claude.json` or
//! `~/.claude/settings.json` that the login check reads and that wins over
//! a plan login there: the key the move would make live
//! (`usage_cmd::CallVia::HomeKey`). It is not a call on that plan login,
//! so the refresh guard of issue #3854, which reads that login's file, is
//! not applied to it: a live plan login whose refresh token has ended,
//! the case where a move onto the key is most needed, does not keep the
//! key out. With no key set there, as the login check reads it, no call is
//! made and the move goes on to that check, which refuses it with its own
//! line and ALERT; should the key go between the two reads, the call does
//! not start and the key stays out (`CallFault::NoHomeKey`). Its cost
//! is the credit login's: one real call on the key in each cycle that would
//! move onto it, at most one per cycle, billed a few tokens when accepted.
//!
//! When to move, and which login is next, are decided as before. A login
//! whose call was already accepted this cycle is not called again. No call
//! is made by a read-only cycle (`--dry-run`), without a check installed,
//! or for a move to a plan login. Under the lock, [`hold`] rules out a
//! replacement without its accepted call. Shared revalidation can still
//! keep the original target for a move other than an upgrade.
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
//! line and no new decision. The decision is returned as it
//! stands, and the stop check that follows in `run_cycle` ends the cycle.
//!
//! Issue #3818: on a host whose `--models` setting names a model, the same
//! loop makes the model entry call (`model_entry`) before a move onto a
//! login whose reading has no week for it, plan logins included. On a
//! credit login with no accepted call this cycle, that one call names the
//! model and is also this check, except after a failed exit or an empty
//! answer. Its answer, folded, is handled here as above, with the model
//! named in its line. Issue #3824: a limit answer writes only an ordinary
//! bounded record for that model, and nothing for the whole login. No answer is a fault on this host or of the run,
//! not an answer about the model, so it keeps the login out as above. A
//! failed exit or an empty answer does not show whether the login accepts a
//! call, since the model flag alone may have failed it. So, as
//! `model_entry` has it, that answer does not stop the move, and this check
//! is then made by its own call, with no model named, on the next pass: the
//! login is checked by both, and only in that case gets two calls. The
//! check under the lock rules out entry for either need ([`hold`]).

use super::super::cycle::Ctx;
use super::super::decide::{Decision, Reason};
use super::super::log::{Sink, msg};
use super::super::measure::timeout_quiet;
use super::super::observe::{Measurement, Snap};
use super::model_entry;
use crate::commands::profile::ProfileError;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::overflow::PLATFORM_TIER;
use crate::commands::profile::usage_cmd::{CallAnswer, CallReply};
use amplihack_utils::limit_model::LimitModel;

/// The login `m` moves to on credits or on the API key, when it has no
/// accepted call this cycle: a credit login (an entry of `snap`'s decision
/// order whose tier is not the API key's, as `decide_with` counts it), the
/// credit fallback taken for want of plan room, or, issue #3997, the
/// API-key profile ([`key_move`]).
fn unchecked_move<'a>(ctx: &Ctx, snap: &Snap, m: &'a Measurement) -> Option<&'a ProfileName> {
    let fallback = match &m.decision {
        Decision::Swap {
            to,
            reason: Reason::CreditFallback,
        } => Some(to),
        _ => None,
    };
    super::model_avoid::credit_move(snap, m)
        .or(fallback)
        .or_else(|| key_move(ctx, snap, m))
        .filter(|to| !m.seen.extra.accepted.contains_key(*to))
}

/// Issue #3997: the API-key profile `m` moves to, an entry of `snap`'s
/// decision order with the API key's tier. Its login check reads only that
/// a key is set, so an accepted call is the only evidence in a cycle that
/// the key still serves. With no key set where the move would deliver it
/// (`ctx.key_check` refuses), no call is made: the move goes on to that
/// login check, which refuses it with its own line and ALERT, as before.
fn key_move<'a>(ctx: &Ctx, snap: &Snap, m: &'a Measurement) -> Option<&'a ProfileName> {
    let Decision::Swap { to, .. } = &m.decision else {
        return None;
    };
    (is_key(snap, to) && (ctx.key_check)(&ctx.home).is_ok()).then_some(to)
}

/// Whether `name` is the API-key profile of `snap`'s decision order.
fn is_key(snap: &Snap, name: &ProfileName) -> bool {
    snap.decision_overflow()
        .iter()
        .any(|e| &e.name == name && e.tier == PLATFORM_TIER)
}

/// [`unchecked_move`], or, for an ALERT decision, the credit login the
/// cycle would point new launches at when it has no accepted call this
/// cycle.
fn unchecked<'a>(ctx: &Ctx, snap: &Snap, m: &'a Measurement) -> Option<&'a ProfileName> {
    let pointed = (m.decision == Decision::Alert)
        .then_some(m.seen.credit_pointable.as_ref())
        .flatten()
        .filter(|to| !m.seen.extra.accepted.contains_key(*to));
    unchecked_move(ctx, snap, m).or(pointed)
}

/// The decision `m`, after the accepted-call check on each credit login it
/// would move to, with one line in `out` for each call not accepted, and,
/// issue #3818, after the entry call naming the host's model on each login
/// it would move to whose reading has no week for it (`model_entry`). One
/// loop runs both checks until neither is needed, so a target the second
/// decision of either reaches is checked by both. Each login gets at most
/// one call of each check, and a credit login gets its own call only when
/// the entry call on it failed or gave an empty answer. Unchanged for a
/// read-only cycle and without a check installed.
pub(in crate::commands::profile::rotate) fn check(
    ctx: &Ctx,
    snap: &Snap,
    m: Measurement,
    out: &mut Sink,
) -> Result<Measurement, ProfileError> {
    let mut m = super::model_avoid::check(ctx, snap, m)?; // Issue #3768.
    if ctx.read_only {
        return Ok(m);
    }
    loop {
        let credit = ctx.call_check.zip(unchecked(ctx, snap, &m).cloned());
        let need = model_entry::needed(ctx, snap, &m);
        if ctx.stopping() || (credit.is_none() && need.is_none()) {
            break;
        }
        m = match (credit, need, ctx.entry_check) {
            // Issue #3818: a model entry call is needed, and when the login
            // is also a credit login with no accepted call, the one call
            // naming the model is its accepted-call check too, when the
            // login answered it.
            (credit, Some((to, model)), Some(call)) => {
                let reply = call(ctx, &to, is_key(snap, &to), model, timeout_quiet());
                if ctx.stopping() {
                    break;
                }
                // A failed exit or an empty answer allows the model half
                // with its line, and leaves a credit login's own check to a
                // call with no model on the next pass.
                if credit.is_none() || reply == CallReply::Failed {
                    model_entry::answer(ctx, snap, m, (to, model), reply, out)?
                } else {
                    entered(ctx, snap, m, to, reply.into(), Some((model, reply)), out)?
                }
            }
            (Some((call, to)), _, _) => {
                let answer = call(ctx, &to, is_key(snap, &to), timeout_quiet());
                if ctx.stopping() {
                    break;
                }
                entered(ctx, snap, m, to, answer, None, out)?
            }
            _ => break,
        };
    }
    Ok(m)
}

/// The `answer` to the accepted-call check on the credit login `to`: an
/// accepted call allows the move; any other keeps the login out for this
/// cycle, with its line, and the decision is taken again.
/// Issue #3818: when the call was the entry call naming `model`, its reply
/// is given too (accepted, a limit or no answer; never a failed exit, which
/// `check` hands to `model_entry`), the line names the model, and a limit
/// answer writes only an ordinary record for that model, with its own line.
fn entered(
    ctx: &Ctx,
    snap: &Snap,
    mut m: Measurement,
    to: ProfileName,
    answer: CallAnswer,
    model: Option<(LimitModel, CallReply)>,
    out: &mut Sink,
) -> Result<Measurement, ProfileError> {
    let t = (ctx.now)();
    if answer == CallAnswer::Accepted {
        if model.is_some() {
            m.seen.extra.model_entry.allowed.insert(to.clone());
        }
        m.seen.extra.accepted.insert(to, t);
        return Ok(m);
    }
    let key = is_key(snap, &to);
    out.emit(t, &not_entered(&to, key, answer, model.map(|(m, _)| m)));
    if let Some((model, CallReply::Limit { reset, .. })) = model {
        let record = model_entry::record(ctx, &to, model, reset, t);
        out.emit(t, &msg::model_entry_recorded(&to, model, record));
    }
    // Issue #3768: a login passed over for its model record is passed over
    // only while another usable credit login has none. The decline may have
    // removed the last such login, so `again` drops the set and
    // `model_avoid::check` decides it again with the declines counted.
    model_entry::again(ctx, snap, m, |extra| {
        extra.declined.insert(to);
    })
}

/// The decision `m` reached under the lock on the snapshot `snap`, with a
/// move on credits ([`unchecked_move`]) that has no accepted call this
/// cycle, or, issue
/// #3818, to a login that needs a model entry call and had none, turned
/// into a stay. Unchanged for a read-only cycle and without a check
/// installed.
pub(in crate::commands::profile::rotate) fn hold(
    ctx: &Ctx,
    snap: &Snap,
    mut m: Box<Measurement>,
) -> Box<Measurement> {
    let note = if ctx.call_check.is_some()
        && !ctx.read_only
        && let Some(to) = unchecked_move(ctx, snap, &m)
    {
        format!("revalidate: staying because login {to} had no accepted call this cycle")
    } else if let Some((to, model)) = model_entry::needed(ctx, snap, &m) {
        format!(
            "revalidate: staying because login {to} had no {} entry call this cycle",
            model.noun()
        )
    } else {
        return m;
    };
    m.note = Some(note);
    m.decision = Decision::Stay;
    m.tag = None;
    m
}

/// The line for a call on `name`, a credit login or, with `key`, the API-key
/// profile (issue #3997) the cycle would move to, that was not accepted. A call that got no answer names its cause, which
/// is this host's or the run's, not the login's. Issue #3818: a call that
/// named `model` (the entry call) says so.
pub(in crate::commands::profile::rotate) fn not_entered(
    name: &ProfileName,
    key: bool,
    answer: CallAnswer,
    model: Option<LimitModel>,
) -> String {
    let kind = if key {
        "API-key profile"
    } else {
        "credit login"
    };
    let head = format!("overflow: {kind} {name} not entered this cycle;");
    let call = match model {
        Some(m) => format!("a call on it naming {}", m.noun()),
        None => "a call on it".to_string(),
    };
    match answer {
        CallAnswer::SpendLimit { .. } => {
            format!("{head} {call} was answered with a spend limit")
        }
        CallAnswer::Unanswered(fault) => {
            format!("{head} no answer to {call}: {}", fault.as_str())
        }
        CallAnswer::Declined | CallAnswer::Accepted => {
            format!("{head} {call} was declined")
        }
    }
}
