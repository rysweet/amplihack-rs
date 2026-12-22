//! Issue #4035: the model week that was not read in this cycle, and the most
//! it can have risen since it was read.

use super::super::super::cycle::Ctx;
use super::super::super::decide::Probed;
use super::super::super::decide::target::model_room::named;
use super::super::super::measure;
use super::super::Measurement;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::probe_limits::ProbeMode;
use crate::commands::profile::usage_older;
use crate::commands::profile::usage_parse::UsageWindow;
use amplihack_utils::limit_model::LimitModel;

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
/// read ([`usage_older::risen`]). `None` with no such week, and where no
/// `/usage` text is run that could correct the figure (a dry run, the probe
/// method `direct`): the kept week then stands as it is.
pub(in crate::commands::profile::rotate) fn risen(
    ctx: &Ctx,
    m: &Measurement,
    name: &ProfileName,
    p: &Probed,
) -> Option<f64> {
    if ctx.read_only || measure::mode_quiet() == ProbeMode::Direct {
        return None;
    }
    let s = &ctx.settings;
    let known = m.seen.extra.model_evidence.as_ref()?.get(name)?;
    let week = p.windows.week.map(|w| (w.used, w.resets_at));
    let ignored = |w: &UsageWindow| {
        let model = LimitModel::parse(&w.label);
        model.is_some_and(|m| s.overflow_ignores_model_week.contains(m.noun()))
    };
    (p.windows.week_models.iter())
        .filter(|w| named(s.models, w) && !ignored(w) && kept(w, p, m.measured_at))
        .filter(|w| w.used_percentage < f64::from(s.week_at))
        .map(|w| {
            let then = known.all_models.get(&w.label).copied();
            usage_older::risen(w.used_percentage, then, week).min(100.0)
        })
        .reduce(f64::max)
}
