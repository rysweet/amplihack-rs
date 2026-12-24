//! Issue #4035: the model week that was not read in this cycle, and the most
//! it can have risen since it was read.

use super::super::super::cycle::Ctx;
use super::super::super::decide::Probed;
use super::super::super::decide::target::model_room::named;
use super::super::super::measure;
use super::super::Measurement;
use crate::commands::profile::auto_switch::StoredUsage;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::probe_limits::ProbeMode;
use crate::commands::profile::usage_older::{self, Figure};
use crate::commands::profile::usage_parse::UsageWindow;

/// The open stored model weeks that may stand for the login `key` in `name`,
/// from the stored reading `profile usage` shows ([`StoredUsage::model_weeks`]).
/// Cycle readings, the ranking and the confirming reread of a swap target
/// all take a login's stored weeks here (issue #3689). Issue #4035: each
/// with the all-models week when it was last read.
pub(super) fn stored_weeks(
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

/// Whether the model week `w` of the probe `p` was read before it: in an
/// earlier cycle, or before the stored reading `p` shows.
pub(in crate::commands::profile::rotate) fn kept(
    w: &UsageWindow,
    p: &Probed,
    measured_at: i64,
) -> bool {
    let read = p.observed_at.unwrap_or(measured_at).min(measured_at);
    w.observed_at.is_some_and(|at| at < read)
}

/// The week the live login `name` is judged on for the models the host names
/// and whose week was not read in this cycle: the largest of the [`kept`]
/// weeks below `--week-at`, each with the most it can have risen since it was
/// read ([`usage_older::risen`]). One at or above it stands as it is: the
/// move is due, and a week that can have reached 100% is not a spent one.
/// `--overflow-ignores-model-week` changes nothing here, since a model that
/// `--models` names counts on the live login despite it (issue #3885).
/// `None` with no such week, and where no `/usage` text is run that could
/// correct the figure (a dry run, the probe method `direct`): the kept week
/// then stands as it is.
pub(in crate::commands::profile::rotate) fn risen(
    ctx: &Ctx,
    m: &Measurement,
    name: &ProfileName,
    p: &Probed,
) -> Option<f64> {
    risen_of(ctx, m, name, p, |_| true)
}

/// Issue #4043: [`risen`] of the models that `--overflow-ignores-model-week`
/// does not name.
pub(in crate::commands::profile::rotate) fn risen_not_ignored(
    ctx: &Ctx,
    m: &Measurement,
    name: &ProfileName,
    p: &Probed,
) -> Option<f64> {
    let ignored = &ctx.settings.overflow_ignores_model_week;
    risen_of(ctx, m, name, p, |w| !ignored.contains(&w.label))
}

/// [`risen`] of the weeks that `of` takes.
fn risen_of(
    ctx: &Ctx,
    m: &Measurement,
    name: &ProfileName,
    p: &Probed,
    of: impl Fn(&UsageWindow) -> bool,
) -> Option<f64> {
    if ctx.read_only || measure::mode_quiet() == ProbeMode::Direct {
        return None;
    }
    let s = &ctx.settings;
    let known = m.seen.extra.model_evidence.as_ref()?.get(name)?;
    let week = p.windows.week.map(|w| (w.used, w.resets_at));
    (p.windows.week_models.iter())
        .filter(|w| named(s.models, w) && kept(w, p, m.measured_at) && of(w))
        .filter(|w| w.used_percentage < f64::from(s.week_at))
        .map(|w| {
            let then = known.all_models.get(&w.label).copied();
            usage_older::risen(w.used_percentage, then, week).min(100.0)
        })
        .reduce(f64::max)
}
