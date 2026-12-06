//! Keep model observations apart from the time and reset of an aggregate read.

use super::super::cycle::Ctx;
use super::super::decide::{Probed, Reading};
use super::Snap;
use crate::commands::profile::auto_switch;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::usage_parse::UsageWindow;
use std::collections::BTreeMap;

pub(super) fn apply(
    ctx: &Ctx,
    snap: &Snap,
    name: &ProfileName,
    probe: &mut Probed,
    measured_at: i64,
    now: i64,
    stale: bool,
) {
    let Some(account) = snap.measured_account(name) else {
        return;
    };
    let previous = ctx.stored.models(name, account);
    update(
        ctx,
        name,
        probe,
        previous.map(|(at, windows)| (at, windows.week_models.as_slice())),
        measured_at,
        now,
        stale,
    );
}

pub(in crate::commands::profile::rotate) fn reread(
    ctx: &Ctx,
    name: &ProfileName,
    old: &Probed,
    probe: &mut Probed,
    measured_at: i64,
    now: i64,
) {
    let stale = match ctx.rs.load_ledger() {
        Ok(ledger) => ledger.is_some_and(|l| l.high_water.below(name.as_str(), probe, now)),
        Err(_) => true,
    };
    update(
        ctx,
        name,
        probe,
        Some((
            old.observed_at.unwrap_or(measured_at),
            &old.windows.week_models,
        )),
        now,
        now,
        stale,
    );
}

fn update(
    ctx: &Ctx,
    name: &ProfileName,
    probe: &mut Probed,
    previous: Option<(i64, &[UsageWindow])>,
    measured_at: i64,
    now: i64,
    stale: bool,
) {
    if probe.reading == Reading::Failed || probe.unknown || probe.still_running {
        return;
    }
    let mut models = BTreeMap::<String, UsageWindow>::new();
    let mut insert = |mut window: UsageWindow, at: i64, direct: bool| {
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
        if models
            .get(&window.label)
            .is_none_or(|old| old.observed_at <= window.observed_at)
        {
            models.insert(window.label.clone(), window);
        }
    };
    if let Some(stored) = auto_switch::fresh_reading(ctx.store.root(), name.as_str(), i64::MAX, now)
    {
        for window in stored.week_models {
            insert(
                UsageWindow {
                    label: window.label,
                    used_percentage: window.used_percentage,
                    resets_text: None,
                    resets_at: window.resets_at,
                    observed_at: Some(window.observed_at),
                },
                stored.observed_at,
                false,
            );
        }
    }
    if let Some((at, previous)) = previous {
        for window in previous {
            insert(window.clone(), at, false);
        }
    }
    if !stale {
        let at = probe.observed_at.unwrap_or(measured_at);
        for window in &probe.windows.week_models {
            insert(window.clone(), at, !probe.carried && !probe.passive);
        }
    }
    if !models.is_empty() || !probe.windows.week_models.is_empty() {
        probe.set_model_weeks(models.into_values().collect());
    }
}
