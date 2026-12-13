//! Issue #3818: before a move onto a login whose reading has no week for a
//! model this host's sessions use, one call naming that model on the login.
//!
//! A login with no allowance for a model reports no week for it, and a call
//! on that model meets the organisation's spend limit. On a host whose
//! `--models` setting names a model, when the cycle's decision is a move
//! onto a login (not the API-key profile) whose probe carries no week for
//! the first named model that has none, with no record of a limit on that
//! model standing for it and no call naming the model accepted on it this
//! cycle, the cycle makes one call on the login with `--model <model>`
//! ([`needed`], [`check`]). The call is made in the entry loop of
//! `credit_entry::check`, so a target that loop's second decision reaches is
//! checked by both checks, and once per login a cycle.
//!
//! An accepted call allows the move. A limit answer writes a record of a
//! limit on that model for the login (`step_model::entry_record`), keeps
//! the login out for the cycle, and the cycle decides again on the same
//! readings ([`refuse`]). The #3768
//! model check (`model_check`) does not call for these ordinary records,
//! including on credit logins. Their end is bounded to seven days, with
//! unusable resets treated as missing here (issue #3824). A failed exit,
//! an empty answer or no answer writes nothing and the move goes ahead as it would
//! have, with one line naming the cause: a fault on this side must not stop
//! a move ([`unchecked`]). A move onto a credit login still waits on its own
//! #3627 call (`credit_entry`): after a failed exit or an empty answer that
//! call is made with no model named, and no answer decides it as it does
//! there. When the decision under the lock moves onto a login that needs a
//! call and had none this cycle, the cycle stays (`credit_entry::hold`). No
//! call is made by a read-only cycle, without a check installed
//! (`Ctx::entry_check`) or on a host with no setting.
//!
//! The model is named as `claude --model` takes it, the noun in lower case.

use super::super::cycle::Ctx;
use super::super::decide::target_seen::Extra;
use super::super::decide::{Decision, Reading};
use super::super::fresh::{self, Reread};
use super::super::ledger::model_limit;
use super::super::log::{Sink, msg};
use super::super::observe::{Measurement, Snap, decide_with};
use super::super::step_block::model::entry_record;
use super::model_check;
use crate::commands::profile::ProfileError;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::overflow::PLATFORM_TIER;
use crate::commands::profile::usage_cmd::{self, CallReply};
use crate::commands::profile::usage_parse::UsageWindow;
use amplihack_utils::limit_model::LimitModel;
use std::collections::BTreeSet;
use std::time::Duration;

/// The entry call: what one call naming the model on the login showed.
/// `live` says the login is the one in `~/.claude`.
pub(in crate::commands::profile::rotate) type EntryCheckFn =
    fn(&Ctx, &ProfileName, bool, LimitModel, Duration) -> CallReply;

/// The production entry call: one short `claude -p` call under `name`'s
/// login, with `--model` set to the model's noun in lower case, ended at
/// `timeout` (`usage_cmd::call_reply`).
pub(in crate::commands::profile::rotate) fn check(
    ctx: &Ctx,
    name: &ProfileName,
    live: bool,
    model: LimitModel,
    timeout: Duration,
) -> CallReply {
    let model = model.noun().to_ascii_lowercase();
    usage_cmd::call_reply(&ctx.store, name, live, Some(&model), timeout)
}

/// The logins this cycle's entry calls allowed, and those they refused.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Entries {
    /// A call naming the model was accepted, or failed or got no answer,
    /// so the move goes ahead.
    pub(in crate::commands::profile::rotate) allowed: BTreeSet<ProfileName>,
    /// A call naming the model met a limit: kept out for the cycle.
    pub(in crate::commands::profile::rotate) refused: BTreeSet<ProfileName>,
}

impl Entries {
    /// Whether an entry call on `name` has an outcome this cycle.
    fn decided(&self, name: &ProfileName) -> bool {
        self.allowed.contains(name) || self.refused.contains(name)
    }
}

impl Extra {
    /// The logins the decision counts as without room this cycle: credit
    /// logins whose call was declined (#3627) or passed over for a model
    /// record (#3768), and logins an entry call refused (#3818).
    pub(in crate::commands::profile::rotate) fn kept_out(
        &self,
    ) -> impl Iterator<Item = &ProfileName> {
        self.declined
            .iter()
            .chain(&self.model_avoided)
            .chain(&self.model_entry.refused)
    }

    /// Whether [`kept_out`](Self::kept_out) holds `name`.
    pub(in crate::commands::profile::rotate) fn keeps_out(&self, name: &ProfileName) -> bool {
        self.declined.contains(name)
            || self.model_avoided.contains(name)
            || self.model_entry.refused.contains(name)
    }
}

/// The login `m` moves to and the model to name in a call on it, when one is
/// needed: an entry check installed, a cycle that is not read-only, a host
/// whose setting names a model, a move onto a login that is not the API-key
/// profile and has no entry outcome this cycle, and a first named model for
/// which its probe (with stored evidence merged, without the weeks records
/// added) carries no week, no record stands in the ledger the decision reads
/// and no call naming it was accepted this cycle. A target missing from the
/// probes, or whose probe failed, has no week.
pub(in crate::commands::profile::rotate) fn needed(
    ctx: &Ctx,
    snap: &Snap,
    m: &Measurement,
) -> Option<(ProfileName, LimitModel)> {
    let models = ctx.settings.models;
    if ctx.entry_check.is_none() || ctx.read_only || models.is_empty() {
        return None;
    }
    let Decision::Swap { to, .. } = &m.decision else {
        return None;
    };
    let key = snap.decision_overflow();
    if key.iter().any(|e| &e.name == to && e.tier == PLATFORM_TIER) {
        return None;
    }
    let extra = &m.seen.extra;
    if extra.model_entry.decided(to) {
        return None;
    }
    let ledger = model_check::load(ctx, &extra.model_accepted).ok().flatten();
    let none = model_limit::ModelLimits::default();
    let limits = ledger.as_ref().map_or(&none, |l| &l.model_limits);
    let weeks = weeks_of(m, to, limits);
    let now = (ctx.now)();
    let missing = models.iter().find(|&model| {
        let week = weeks
            .iter()
            .any(|w| LimitModel::parse(&w.label) == Some(model));
        let record = limits
            .get(to.as_str(), model)
            .is_some_and(|r| r.stands(model, now, &weeks));
        let accepted = extra.model_accepted.contains_key(&(to.clone(), model));
        !week && !record && !accepted
    })?;
    Some((to.clone(), missing))
}

/// The measured per-model weeks of `to`'s probe in `m`: the weeks a record
/// added taken off. None for a target missing from the probes or whose
/// probe failed.
fn weeks_of(
    m: &Measurement,
    to: &ProfileName,
    limits: &model_limit::ModelLimits,
) -> Vec<UsageWindow> {
    let probe = m
        .probed
        .as_ref()
        .and_then(|(_, probes)| probes.iter().find(|(n, _)| n == to))
        .map(|(_, p)| p)
        .filter(|p| p.reading != Reading::Failed);
    probe.map_or_else(Vec::new, |p| {
        model_limit::measured(limits, to.as_str(), &p.windows.week_models)
    })
}

/// Fixed words for an entry call naming `model` that failed or got no
/// answer, for its one line.
fn cause(model: LimitModel, reply: CallReply) -> String {
    let m = model.noun();
    match reply {
        CallReply::Unanswered(fault) => {
            format!("no answer to a call naming {m}: {}", fault.as_str())
        }
        _ => format!("a call naming {m} failed or gave an empty answer"),
    }
}

/// An entry call naming `model` on `to` that failed or got no answer: one
/// line, nothing written, and the move allowed.
fn unchecked(
    m: &mut Measurement,
    to: ProfileName,
    model: LimitModel,
    reply: CallReply,
    t: i64,
    out: &mut Sink,
) {
    out.emit(
        t,
        &msg::model_entry_unchecked(&to, model, &cause(model, reply)),
    );
    m.seen.extra.model_entry.allowed.insert(to);
}

/// The `reply` to an entry call naming `model` on `to`, a plan login, a
/// credit login already accepted this cycle, or a credit login whose call
/// failed or gave an empty answer (its own call with no model then decides
/// entry, `credit_entry::check`): an accepted call allows the move, a limit
/// answer refuses it ([`refuse`]), and a failed exit, an empty answer or no
/// answer allows it with one line ([`unchecked`]).
pub(in crate::commands::profile::rotate) fn answer(
    ctx: &Ctx,
    snap: &Snap,
    mut m: Measurement,
    (to, model): (ProfileName, LimitModel),
    reply: CallReply,
    out: &mut Sink,
) -> Result<Measurement, ProfileError> {
    let t = (ctx.now)();
    match reply {
        CallReply::Accepted => {
            m.seen.extra.model_entry.allowed.insert(to);
            Ok(m)
        }
        CallReply::Limit { reset, .. } => refuse(ctx, snap, m, (to, model), reset, t, out),
        CallReply::Failed | CallReply::Unanswered(_) => {
            unchecked(&mut m, to, model, reply, t, out);
            Ok(m)
        }
    }
}

/// The record for a limit answer to an entry call naming `model` on `to` at
/// `t`, with the reset it stated: its end, or why none was written.
pub(in crate::commands::profile::rotate) fn record(
    ctx: &Ctx,
    to: &ProfileName,
    model: LimitModel,
    reset: Option<i64>,
    t: i64,
) -> Result<i64, &'static str> {
    // Normalize only entry-created records. Step producers keep their own
    // reset validation and credit-record lifetime. An unusable reset must
    // still leave model evidence here, with the ordinary seven-day fallback.
    let reset = reset.filter(|&reset| {
        reset > t && super::valid_span(&super::OverflowBlock::spend_limit_until(t, reset))
    });
    entry_record(&ctx.rs, to, t, reset, model, false)
}

/// A limit answer to an entry call naming `model` on `to`: the record, one
/// line, the login kept out, and the decision taken again on the same
/// readings, with the freshness gate and the #3768 check. With no probes
/// to decide on, the cycle stays.
fn refuse(
    ctx: &Ctx,
    snap: &Snap,
    m: Measurement,
    (to, model): (ProfileName, LimitModel),
    reset: Option<i64>,
    t: i64,
    out: &mut Sink,
) -> Result<Measurement, ProfileError> {
    let record = record(ctx, &to, model, reset, t);
    out.emit(t, &msg::model_entry_refused(&to, model, record));
    again(ctx, snap, m, |extra| {
        extra.model_entry.refused.insert(to);
    })
}

/// The decision `m` taken again on the same readings with its `Extra`
/// changed by `keep_out`, then the freshness gate and the #3768 check. The
/// passed-over set of #3768 is dropped first, since the login kept out may
/// have been the last other usable credit login, and the lines `m` already
/// had come first. With no probes to decide on, the decision is a stay.
pub(in crate::commands::profile::rotate) fn again(
    ctx: &Ctx,
    snap: &Snap,
    mut m: Measurement,
    keep_out: impl FnOnce(&mut Extra),
) -> Result<Measurement, ProfileError> {
    let Some((probe, probes)) = m.probed.clone() else {
        m.decision = Decision::Stay;
        return Ok(m);
    };
    let mut extra = m.seen.extra.clone();
    keep_out(&mut extra);
    extra.model_avoided.clear();
    let lines = std::mem::take(&mut m.fresh_lines);
    let again = decide_with(ctx, snap, probe, probes, m.measured_at, &extra)?;
    let again = fresh::gate(ctx, snap, again, Reread::Allowed)?;
    let mut m = super::model_avoid::check(ctx, snap, again)?;
    m.fresh_lines.splice(0..0, lines);
    Ok(m)
}
