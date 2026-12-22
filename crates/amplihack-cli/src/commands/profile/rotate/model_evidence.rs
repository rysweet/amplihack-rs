//! Account-bound model observations and their independent weekly resets.

use super::super::cycle::Ctx;
use super::super::decide::{ModelAccount, Probed, Reading};
use super::super::identify::Account;
use super::super::ledger::RotateLedger;
use super::super::ledger::high_water::HighWater;
use super::super::ledger::model_limit::{self, ModelLimits};
use super::{Measurement, Probes, Snap};
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::{self, StoredUsage, kit::State};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::usage_older::Figure;
use crate::commands::profile::usage_parse::UsageWindow;
use std::collections::BTreeMap;

#[path = "model_risen.rs"]
mod model_risen;
pub(in crate::commands::profile::rotate) use model_risen::{kept, risen};

#[derive(Debug, Clone, PartialEq)]
pub(in crate::commands::profile::rotate) struct Known {
    account: Account,
    stored: Vec<UsageWindow>,
    /// Issue #4035: by model label, the all-models week when the stored week
    /// of the model was last read.
    all_models: BTreeMap<String, Figure>,
}

impl Known {
    fn still_expected(&self, ctx: &Ctx, name: &ProfileName) -> bool {
        expected(ctx, name, &self.account)
    }
}

/// Whether model evidence for `account` may stand for `name`. Only a usable
/// record naming another account says no.
///
/// A legacy profile without a record uses its trusted login identity. This
/// cannot adopt a replaced login's windows: a stored week recorded for
/// another login is dropped ([`StoredUsage`] filters on it; a week with no
/// recorded login is kept, issue #3689) and an in-flight reading carries its
/// verified account. Once a record exists, evidence must belong to that
/// account.
///
/// A record or state that cannot be read is not a different account. The
/// evidence is kept, as for a profile without a record, and the cause is
/// written to the rotate log, so a transient read failure never drops a
/// known model week (issue #3670).
pub(in crate::commands::profile::rotate) fn expected(
    ctx: &Ctx,
    name: &ProfileName,
    account: &Account,
) -> bool {
    match recorded_owner(ctx, name, account) {
        Ok(owns) => owns,
        Err(cause) => {
            super::super::daemon::log_line(
                &ctx.rs,
                &format!(
                    "note: model usage for {name} kept; its account record was not read ({cause})"
                ),
            );
            true
        }
    }
}

/// `Ok(false)` only when a usable record names another account.
fn recorded_owner(ctx: &Ctx, name: &ProfileName, account: &Account) -> Result<bool, String> {
    let state = State::new(ctx.store.root()).map_err(|e| e.to_string())?;
    let record = super::super::identity_claims::record(&state, name)?;
    Ok(record.is_none_or(|r| r.names(account)))
}

/// The open stored model weeks that may stand for the login `key` in `name`,
/// from the stored reading `profile usage` shows ([`StoredUsage::model_weeks`]).
/// Cycle readings, the ranking and the confirming reread of a swap target
/// all take a login's stored weeks here (issue #3689). Issue #4035: each
/// with the all-models week when it was last read.
fn stored_weeks(
    stored: Option<&StoredUsage>,
    name: &ProfileName,
    key: [u8; 32],
    now: i64,
) -> Vec<(UsageWindow, Option<Figure>)> {
    stored
        .into_iter()
        .flat_map(|s| s.model_weeks(name.as_str(), key, now))
        .map(|window| {
            let week = UsageWindow {
                label: window.label,
                used_percentage: window.used_percentage,
                resets_text: None,
                resets_at: window.resets_at,
                observed_at: Some(window.observed_at),
            };
            let all = window.all_models;
            (week, all.map(|w| (w.used_percentage, Some(w.resets_at))))
        })
        .collect()
}

/// The cycle's snapshot of `known` with the weeks stored for its login now,
/// read again at confirmation time. A week recorded after the snapshot still
/// stops a move to a target whose model week is spent.
fn stored_now(ctx: &Ctx, name: &ProfileName, known: &Known, now: i64) -> Vec<UsageWindow> {
    let stored = StoredUsage::load(ctx.store.root());
    let key = known.account.usage_key();
    let fresh = stored_weeks(stored.as_ref(), name, key, now).into_iter();
    let fresh = fresh.map(|(week, _)| week);
    known.stored.iter().cloned().chain(fresh).collect()
}

/// Take one view of stored usage for the decision and all its re-decisions.
pub(super) fn snapshot<'a>(
    ctx: &Ctx,
    snap: &Snap,
    names: impl Iterator<Item = &'a ProfileName>,
    now: i64,
) -> BTreeMap<ProfileName, Known> {
    let stored = StoredUsage::load(ctx.store.root());
    names
        .filter_map(|name| {
            let account = snap.measured_account(name)?;
            let models = stored_weeks(stored.as_ref(), name, account.usage_key(), now);
            let read = models.iter();
            let all_models = read.filter_map(|(w, all)| Some((w.label.clone(), (*all)?)));
            Some((
                name.clone(),
                Known {
                    account: account.clone(),
                    all_models: all_models.collect(),
                    stored: models.into_iter().map(|(week, _)| week).collect(),
                },
            ))
        })
        .collect()
}

/// The model evidence of each probe, then, issue #3706, each step record of
/// a limit on one model standing for its login (`model_limit::apply`). A
/// week a record added is taken off first, so the merge reads only what was
/// measured. Issue #3818: only the records this host's `--models` counts.
pub(super) fn apply<'a>(
    ctx: &Ctx,
    snap: &Snap,
    known: &BTreeMap<ProfileName, Known>,
    probes: impl Iterator<Item = (&'a ProfileName, &'a mut Probed)>,
    ledger: Option<&RotateLedger>,
    measured_at: i64,
    now: i64,
) {
    let none = ModelLimits::default();
    let limits = ledger.map_or(&none, |l| &l.model_limits);
    let counted = limits.counted(ctx.settings.models); // Issue #3818.
    for (name, probe) in probes {
        model_limit::strip(probe, limits, name);
        let high_water = ledger.map(|l| &l.high_water);
        evidence(
            ctx,
            snap,
            known,
            (name, &mut *probe),
            high_water,
            measured_at,
            now,
        );
        model_limit::apply(probe, &counted, name, now);
    }
}

/// One probe's model evidence, for [`apply`].
fn evidence(
    ctx: &Ctx,
    snap: &Snap,
    known: &BTreeMap<ProfileName, Known>,
    (name, probe): (&ProfileName, &mut Probed),
    high_water: Option<&HighWater>,
    measured_at: i64,
    now: i64,
) {
    let account = snap
        .measured_account(name)
        .filter(|account| expected(ctx, name, account));
    let Some(account) = account else {
        probe.set_model_weeks(Vec::new());
        return;
    };
    let key = account.usage_key();
    let stored = known
        .get(name)
        .filter(|known| known.account.usage_key() == key)
        .map_or(&[][..], |known| known.stored.as_slice());
    let previous = ctx.stored.models(key).map(|windows| (measured_at, windows));
    let stale = high_water.is_some_and(|h| h.below_aggregate(name.as_str(), probe, now));
    update(probe, key, stored, previous, measured_at, now, stale);
}

/// A fresh reading of `name` taken after the decision, with the model
/// evidence the decision had and, issue #3706, its login's standing records
/// of a limit on one model, as [`apply`] gives them.
pub(in crate::commands::profile::rotate) fn reread(
    ctx: &Ctx,
    name: &ProfileName,
    old: &Probed,
    probe: &mut Probed,
    m: &Measurement,
    now: i64,
) {
    let ledger = ctx.rs.load_ledger();
    let limits = limits_of(&ledger);
    model_limit::strip(probe, &limits, name);
    let mut old = old.clone();
    model_limit::strip(&mut old, &limits, name);
    evidence_again(ctx, name, &old, probe, m, &ledger, now);
    model_limit::apply(probe, &limits.counted(ctx.settings.models), name, now);
}

/// Issue #3706: `probes` as measured, without the weeks the records of a
/// limit on one model added, for what the watch keeps as evidence
/// (`Stored::keep_cycle`). An added week is never kept as a measured one.
pub(in crate::commands::profile::rotate) fn measured(
    ctx: &Ctx,
    snap: &Snap,
    probes: Option<&Probes>,
) -> Option<Probes> {
    let (live, others) = probes?;
    let limits = limits_of(&ctx.rs.load_ledger());
    let mut live = live.clone();
    if let Some(name) = snap.measured_live() {
        model_limit::strip(&mut live, &limits, name);
    }
    let others = others.iter().map(|(name, p)| {
        let mut p = p.clone();
        model_limit::strip(&mut p, &limits, name);
        (name.clone(), p)
    });
    Some((live, others.collect()))
}

/// The records of a ledger load; none when it is missing or unreadable.
fn limits_of(ledger: &Result<Option<RotateLedger>, ProfileError>) -> ModelLimits {
    match ledger {
        Ok(Some(l)) => l.model_limits.clone(),
        _ => ModelLimits::default(),
    }
}

/// [`reread`]'s model evidence, on the ledger it loaded.
fn evidence_again(
    ctx: &Ctx,
    name: &ProfileName,
    old: &Probed,
    probe: &mut Probed,
    m: &Measurement,
    ledger: &Result<Option<RotateLedger>, ProfileError>,
    now: i64,
) {
    let Some(known) = m
        .seen
        .extra
        .model_evidence
        .as_ref()
        .and_then(|known| known.get(name))
    else {
        if probe.windows.model_account.is_some() {
            probe.set_model_weeks(Vec::new());
        }
        return;
    };
    if !known.still_expected(ctx, name) {
        probe.set_model_weeks(Vec::new());
        return;
    }
    let key = known.account.usage_key();
    let stale = match ledger {
        Ok(ledger) => ledger
            .as_ref()
            .is_some_and(|l| l.high_water.below_aggregate(name.as_str(), probe, now)),
        Err(cause) => {
            super::super::daemon::log_line(
                &ctx.rs,
                &format!(
                    "note: model usage for {name} kept as stale; the rotate ledger was not read ({cause})"
                ),
            );
            true
        }
    };
    let previous = (old.windows.model_account == Some(ModelAccount::Verified(key))).then_some((
        old.observed_at.unwrap_or(m.measured_at),
        old.windows.week_models.as_slice(),
    ));
    let stored = stored_now(ctx, name, known, now);
    update(probe, key, &stored, previous, now, now, stale);
}

/// Stored evidence for the move kept for a live login that cannot run
/// (issue #2820, `fresh_unconfirmed.rs`), read again as in [`reread`]. A
/// model window can expire between measurement and confirmation. Issue
/// #3706: with a week at 100% for each record of a limit on one model
/// standing for `name`, so a target that could not be read still meets the
/// model rule.
pub(in crate::commands::profile::rotate) fn stored_for(
    ctx: &Ctx,
    m: &Measurement,
    name: &ProfileName,
) -> Vec<UsageWindow> {
    let now = (ctx.now)();
    let stored = m
        .seen
        .extra
        .model_evidence
        .as_ref()
        .and_then(|known| known.get(name))
        .filter(|known| known.still_expected(ctx, name))
        .map_or_else(Vec::new, |known| stored_now(ctx, name, known, now));
    let limits = limits_of(&ctx.rs.load_ledger()).counted(ctx.settings.models);
    let more = model_limit::added(&limits, name.as_str(), &stored, now);
    stored.into_iter().chain(more).collect()
}

/// Use the newest dated evidence, retaining its independent reset. A
/// session or aggregate peak can prevent a lower replacement, but an
/// increase in a model week still counts. An undated increase keeps the
/// open dated observation's reset and time.
fn update(
    probe: &mut Probed,
    key: [u8; 32],
    stored: &[UsageWindow],
    previous: Option<(i64, &[UsageWindow])>,
    measured_at: i64,
    now: i64,
    stale: bool,
) {
    if probe.reading == Reading::Failed || probe.unknown || probe.still_running {
        return;
    }
    let mut models = BTreeMap::<String, UsageWindow>::new();
    for (at, windows) in [(measured_at, stored)].into_iter().chain(previous) {
        for w in windows {
            insert(&mut models, w, at, now, false, false);
        }
    }
    // RowReader results are stamped at the probe boundary. Internally
    // constructed probes can also come from the already identified login.
    let provided = probe
        .windows
        .model_account
        .is_none_or(|account| account == ModelAccount::Verified(key));
    if provided {
        let at = probe.observed_at.unwrap_or(measured_at);
        for w in &probe.windows.week_models {
            // A previously combined probe can be decided again in the same
            // cycle. Its retained windows keep their own observation time.
            let direct =
                !probe.passive && !probe.carried && w.observed_at.is_none_or(|seen| seen == at);
            insert(&mut models, w, at, now, direct, stale);
        }
    }
    if !models.is_empty() || !probe.windows.week_models.is_empty() {
        probe.set_model_weeks(models.into_values().collect());
        probe.windows.model_account = Some(ModelAccount::Verified(key));
    }
}

fn insert(
    models: &mut BTreeMap<String, UsageWindow>,
    w: &UsageWindow,
    at: i64,
    now: i64,
    direct: bool,
    stale: bool,
) {
    let previous = models
        .get(&w.label)
        .and_then(|old| Some((old.used_percentage, old.resets_at, old.observed_at?)));
    let Some((reset, at)) = auto_switch::update_model_week(
        previous,
        (w.used_percentage, w.resets_at, w.observed_at.unwrap_or(at)),
        now,
        direct,
        stale,
    ) else {
        return;
    };
    if reset.is_some_and(|r| r <= now) {
        models.remove(&w.label);
        return;
    }
    let mut window = w.clone();
    if window.resets_at != reset {
        window.resets_text = None;
    }
    window.resets_at = reset;
    window.observed_at = Some(at);
    models.insert(w.label.clone(), window);
}
