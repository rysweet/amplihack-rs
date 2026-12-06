//! Keep model observations apart from the time and reset of an aggregate read.

use super::super::cycle::Ctx;
use super::super::decide::{Probed, Reading};
use super::super::ledger::high_water::HighWater;
use super::{Measurement, Snap};
use crate::commands::profile::auto_switch::{self, StoredUsage};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::usage_parse::UsageWindow;
use std::collections::BTreeMap;

pub(super) fn apply<'a>(
    ctx: &Ctx,
    snap: &Snap,
    probes: impl Iterator<Item = (&'a ProfileName, &'a mut Probed)>,
    high_water: Option<&HighWater>,
    measured_at: i64,
    now: i64,
) -> BTreeMap<ProfileName, Vec<UsageWindow>> {
    let stored = StoredUsage::load(ctx.store.root());
    let mut retained = BTreeMap::new();
    for (name, probe) in probes {
        let Some(account) = snap.measured_account(name) else {
            continue;
        };
        let previous = ctx.stored.models(name, account);
        let stale = high_water.is_some_and(|h| h.below(name.as_str(), probe, now));
        let models: Vec<_> = stored
            .iter()
            .flat_map(|s| s.model_weeks(name.as_str(), account.usage_key(), now))
            .map(|window| UsageWindow {
                label: window.label,
                used_percentage: window.used_percentage,
                resets_text: None,
                resets_at: window.resets_at,
                observed_at: Some(window.observed_at),
            })
            .collect();
        update(
            probe,
            &models,
            previous.map(|(at, windows)| (at, windows.week_models.as_slice())),
            measured_at,
            now,
            stale,
        );
        if !models.is_empty() {
            retained.insert(name.clone(), models);
        }
    }
    retained
}

pub(in crate::commands::profile::rotate) fn reread(
    ctx: &Ctx,
    name: &ProfileName,
    old: &Probed,
    probe: &mut Probed,
    m: &Measurement,
    now: i64,
) {
    let stale = match ctx.rs.load_ledger() {
        Ok(ledger) => ledger.is_some_and(|l| l.high_water.below(name.as_str(), probe, now)),
        Err(_) => true,
    };
    update(
        probe,
        m.seen.stored_models(name),
        Some((
            old.observed_at.unwrap_or(m.measured_at),
            &old.windows.week_models,
        )),
        now,
        now,
        stale,
    );
}

fn update(
    probe: &mut Probed,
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
    let mut insert = |mut window: UsageWindow, at: i64, direct: bool, only_increases: bool| {
        let from_this_read = direct && window.observed_at.is_none_or(|seen| seen == at);
        let at = window.observed_at.unwrap_or(at);
        if at > now || !window.used_percentage.is_finite() {
            return;
        }
        let current = window.resets_at.is_some_and(|reset| {
            reset > now
                && auto_switch::plausible_window(window.used_percentage, reset, now).is_some()
        });
        if !(current || from_this_read) {
            return;
        }
        window.observed_at = Some(at);
        let previous = models.get(&window.label);
        let replace = if !current {
            // With no usable reset, use the higher of the fresh and
            // retained percentages for this decision.
            window.resets_at = None;
            previous.is_none_or(|old| {
                old.observed_at <= Some(at) && window.used_percentage > old.used_percentage
            })
        } else if only_increases {
            from_this_read
                && auto_switch::model_week_increases(
                    previous.map(|w| (w.used_percentage, w.resets_at, w.observed_at.unwrap_or(at))),
                    window.used_percentage,
                    window.resets_at,
                    at,
                    now,
                )
        } else {
            previous.is_none_or(|old| old.observed_at <= window.observed_at)
        };
        if replace {
            models.insert(window.label.clone(), window);
        }
    };
    for window in stored {
        insert(window.clone(), measured_at, false, false);
    }
    if let Some((at, previous)) = previous {
        for window in previous {
            insert(window.clone(), at, false, false);
        }
    }
    let at = probe.observed_at.unwrap_or(measured_at);
    // Passive windows came from the same store, where identity was checked
    // above. Only live observations and in-memory carry-forward enter here.
    if !probe.passive {
        for window in &probe.windows.week_models {
            insert(window.clone(), at, !probe.carried, stale);
        }
    }
    if !models.is_empty() || !probe.windows.week_models.is_empty() {
        probe.set_model_weeks(models.into_values().collect());
    }
}
