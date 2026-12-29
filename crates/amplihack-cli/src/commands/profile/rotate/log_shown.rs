//! What the rotate log shows for each login (issue #1844): the windows as
//! read, so an exhausted login keeps its weekly figure. Display only: no
//! decision reads it.

use super::super::cycle::Ctx;
use super::super::decide::last_good::LAST_GOOD_MAX_AGE_SECS;
use super::super::decide::target_msg::annotate;
use super::super::decide::{Probed, Reading};
use super::super::fresh::{MAX_READING_AGE_SECS, read_at};
use super::super::observe::{Measurement, Snap, live_name};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::{usage_history, usage_passive};

#[cfg(test)]
#[path = "tests_log_shown.rs"]
mod tests;

/// The decision reading and the figures shown for one login (#1844).
#[derive(Debug, Clone, PartialEq)]
pub struct Shown {
    pub reading: Reading,
    pub session: Option<f64>,
    pub week: Option<f64>,
    /// The deciding model; `None` denotes the all-models week.
    pub week_model: Option<String>,
    /// Reported all-models reset, independent of the deciding model.
    pub week_end: Option<i64>,
    /// Omitted model weeks formatted for the cycle line, including leading commas.
    pub not_counted: String,
    /// The read had not finished when the cycle stopped waiting for it.
    pub still_running: bool,
    /// Issue #2218: the live login of an excluded profile, never probed.
    pub excluded: bool,
    /// Age in whole seconds when the cycle shows figures from a prior
    /// observation.
    pub cached: Option<u64>,
    /// Issue #4026: age in whole seconds of the deciding model's figure when
    /// the cycle did not read it ([`model_age`]); on the cycle line alone.
    pub model_cached: Option<u64>,
    /// Issue #2910 (D11): why the probe said nothing about the login's room,
    /// shown as `unknown, <label>` in place of the figures.
    pub label: Option<&'static str>,
    /// Issue #2910 (D11): what follows the figures (a limit, a week above the
    /// ceiling, the age of a last good reading), or the label.
    pub note: Option<String>,
}

impl Shown {
    pub fn of(p: &Probed) -> Self {
        let week = p.windows.deciding_week();
        Self {
            session: p.windows.session.map(|w| w.used),
            week: week.map(|w| w.used),
            week_end: p.windows.week.and_then(|w| w.resets_at),
            week_model: week.and_then(|w| w.model.map(str::to_owned)),
            still_running: p.still_running,
            ..Self::from_reading(p.reading)
        }
    }

    /// A reading with no windows beyond what it holds itself.
    pub fn from_reading(reading: Reading) -> Self {
        let (session, week) = match reading {
            Reading::Measured { session, week } => (Some(session), Some(week)),
            Reading::Exhausted { session, week } => (session, week),
            Reading::Failed => (None, None),
        };
        Self {
            reading,
            session,
            week,
            week_model: None,
            week_end: None,
            not_counted: String::new(),
            still_running: false,
            excluded: false,
            cached: None,
            model_cached: None,
            label: None,
            note: None,
        }
    }

    /// Issue #2889: `<sep>cached=<n>s` when the figures this reading shows
    /// were read before the cycle's measurement began, else nothing. Fixed
    /// text and one whole number, in the `s=`, `w=` and `reason=` grammar of
    /// the rest of the line.
    pub fn age(&self, sep: &str) -> String {
        self.cached
            .map_or_else(String::new, |n| format!("{sep}cached={n}s"))
    }
}

/// Issue #2889: how old the live reading `live` was at `now`, in whole
/// seconds, when it was read before the cycle began measuring at
/// `measured_at`; `None` otherwise.
///
/// A direct probe and a successful re-read are both dated at or after
/// `measured_at`, so neither is annotated, and a reading with no reading
/// time (carried, unknown, still running or failed, `fresh::read_at`) gives
/// no age rather than a guessed one. The difference is taken with saturating
/// arithmetic on `i64` and a reading time in the future reports `0`, so no
/// age is ever negative or wrapped.
fn cached_age(live: &Probed, measured_at: i64, now: i64) -> Option<u64> {
    let read = read_at(live, measured_at)?;
    if read >= measured_at {
        return None;
    }
    Some(u64::try_from(now.saturating_sub(read)).unwrap_or(0))
}

#[path = "log_model_age.rs"]
mod model_age;
use model_age::model_age;

/// What the log shows for the live login and each candidate (issue #1844):
/// the windows read when the measurement kept its probes, else the
/// readings alone. `live_excluded` (issue #2218, `Snap::live_excluded`)
/// shows the live login as `excluded (not probed)`.
///
/// `now` is the cycle's own clock, the clock that dates the readings, not
/// the wall clock the log line is stamped with. Issue #2889: it gives the
/// live login's `cached=<n>s`, which no candidate carries here; only the
/// cycle line marks a candidate's stored reading ([`cycle_shown`]).
///
/// Issue #2910 (D11): each candidate carries the reason the cycle saw for it
/// (`target_msg::annotate`): an unknown reading with its label and any last
/// good reading, or a limit this cycle or a week above the ceiling.
pub fn shown(m: &Measurement, live_excluded: bool, now: i64) -> (Shown, Vec<(ProfileName, Shown)>) {
    let (mut live, mut others) = shown_all(m);
    for (n, s) in &mut others {
        annotate(&m.seen, n, s);
    }
    live.excluded = live_excluded;
    live.cached = m
        .probed
        .as_ref()
        .and_then(|(p, _)| cached_age(p, m.measured_at, now));
    (live, others)
}

/// Adds the causes and last good figures shown on the cycle line. Issue
/// #3716: a candidate decided on a reading the watch took in an earlier cycle
/// (`carried`, with its reading time) carries that reading's age,
/// `cached=<n>s`, as stored figures.
pub(in crate::commands::profile::rotate) fn cycle_shown(
    ctx: &Ctx,
    snap: &Snap,
    m: &Measurement,
    now: i64,
) -> (Shown, Vec<(ProfileName, Shown)>) {
    let (mut live, mut others) = shown(m, snap.live_excluded, now);
    let probes = m.probed.as_ref().map_or(&[][..], |(_, p)| p.as_slice());
    let live_probe = m.probed.as_ref().map(|(p, _)| p);
    live.model_cached = live_probe.and_then(|p| model_age(p, &live, m.measured_at, now));
    for (name, shown) in &mut others {
        let stored = probes.iter().find(|(n, _)| n == name).map(|(_, p)| p);
        shown.model_cached = stored.and_then(|p| model_age(p, shown, m.measured_at, now));
        if let Some(at) = stored
            .filter(|p| p.carried && p.reading != Reading::Failed)
            .and_then(|p| p.observed_at)
        {
            shown.cached = Some(u64::try_from(now.saturating_sub(at)).unwrap_or(0));
        }
    }
    let root = ctx.store.root();
    let mut history = None;
    let live_profile = live_name(&snap.live);
    let mut cached_figures = |name: &ProfileName| {
        let history = history.get_or_insert_with(|| usage_history::last_observations(root, now));
        let report = usage_passive::last_good(root, name, now, history.get(name.as_str()))?;
        let at = report.observed_at?;
        let mut probe = Probed::from_report(&report);
        // A repeated live fallback can update a model without renewing the
        // aggregates. A later model week was not part of this last reading.
        if Some(name) == live_profile {
            let mut weeks = report.week_models;
            weeks.retain(|w| w.observed_at.is_none_or(|t| t <= at));
            if weeks.len() != probe.windows.week_models.len() {
                probe.set_model_weeks(weeks);
            }
        }
        let figures = Shown::for_models(&probe, ctx.settings.models);
        (figures.reading != Reading::Failed).then_some((at, figures))
    };
    if let Some(label) = m.seen.extra.live_label {
        // A stored or cached figure shows for `MAX_READING_AGE_SECS`.
        let recent = |(at, _): &(i64, Shown)| (0..=MAX_READING_AGE_SECS).contains(&(now - at));
        let aggregate =
            |at, session, week| (at, Shown::from_reading(Reading::Measured { session, week }));
        let held = live_profile
            .and_then(|name| ctx.live_series.held_for_probe(name, now, live_probe))
            .filter(|held| held.at <= now)
            .map(|h| aggregate(h.at, h.session, h.week));
        let stored = live_profile.and_then(&mut cached_figures);
        // Issue #3702: after a restart nothing is held in memory, so the
        // live login's newest usage-history point shows while its session
        // window can be open, as the decision takes it (`live::restored`).
        let restored = live_profile
            .and_then(|name| super::super::fresh::live::restored(ctx, name, now))
            .map(|(point, week)| aggregate(point.at, point.session, week));
        let cached = live_probe
            .and_then(|probe| probe.observed_at)
            .filter(|&at| live.cached.is_some() && at <= now)
            .map(|at| (at, live.clone()));
        // Issue #3702: the reading the live step accepted shows, with its
        // age, until a newer one replaces it or its window has closed
        // (`Series::held_for_probe`), even during a long run of refusals.
        // A restarted rotator shows the restored point under the same bound.
        let previous = (stored.into_iter().chain(cached).filter(recent))
            .chain(held)
            .chain(restored)
            .max_by_key(|(at, _)| *at);
        annotate_failure(&mut live, label.as_str(), previous, now, i64::MAX);
        live.show_fallback_week(label, live_probe);
    }
    for (name, shown) in &mut others {
        if shown.reading == Reading::Failed
            && let Some(label) = m.seen.extra.labels.get(name)
        {
            // Use the same history and newer-reading check as candidate ranking.
            let last_good = m
                .seen
                .extra
                .last_good
                .as_ref()
                .and_then(|readings| readings.get(name))
                .filter(|reading| m.seen.extra.older_by(name, reading.at).is_none())
                .map(|reading| {
                    (
                        reading.observed_at.unwrap_or(reading.at),
                        Shown::from_reading(reading.reading),
                    )
                });
            let previous = cached_figures(name)
                .into_iter()
                .chain(last_good)
                .max_by_key(|(at, _)| *at);
            annotate_failure(shown, label.as_str(), previous, now, LAST_GOOD_MAX_AGE_SECS);
        }
    }
    (live, others)
}

fn annotate_failure(
    shown: &mut Shown,
    label: &'static str,
    previous: Option<(i64, Shown)>,
    now: i64,
    max_age: i64,
) {
    let cached = previous.and_then(|(at, mut figures)| {
        let age = now.checked_sub(at)?;
        if !(0..=max_age).contains(&age) {
            return None;
        }
        figures.cached = Some(age as u64);
        Some(figures)
    });
    *shown = cached.unwrap_or_else(|| Shown::from_reading(Reading::Failed));
    shown.label = Some(label);
}

fn shown_all(m: &Measurement) -> (Shown, Vec<(ProfileName, Shown)>) {
    match &m.probed {
        Some((live, probes)) => (
            Shown::for_models(live, m.seen.models),
            probes
                .iter()
                .map(|(n, p)| (n.clone(), Shown::for_models(p, m.seen.models)))
                .collect(),
        ),
        None => (
            Shown::from_reading(m.live),
            m.others
                .iter()
                .map(|(n, r)| (n.clone(), Shown::from_reading(*r)))
                .collect(),
        ),
    }
}

/// The shown reading of `name`, `failed` when it was not measured.
pub fn shown_of(others: &[(ProfileName, Shown)], name: &ProfileName) -> Shown {
    others
        .iter()
        .find(|(n, _)| n == name)
        .map_or_else(|| Shown::of(&Probed::failed()), |(_, s)| s.clone())
}

/// A percentage as a whole number, rounded down; 0 for anything below 0 or
/// not finite. The one rounding of every rotate line, `msg::usage` and the
/// issue #2910 lines (`decide::target_msg`) alike.
pub(in crate::commands::profile::rotate) fn pct(p: f64) -> u64 {
    if p.is_finite() && p > 0.0 {
        p.floor() as u64
    } else {
        0
    }
}

/// `s=<n>% w=<n>%` with `sep` between, from the windows read (#1844):
/// exhausted shows its stored figures; no session window is `s=0%`, as
/// in D1 (#1846), so a weekly-only login never logs a session limit it
/// does not have. An unread week is `w=?`, failed `failed`, in flight
/// `unknown, still running`. Issue #2889: a measured or exhausted
/// reading read before this cycle's measurement began ends
/// `{sep}cached=<n>s` (`Shown::age`).
pub(in crate::commands::profile::rotate) fn usage(r: &Shown, sep: &str) -> String {
    if r.excluded {
        return excluded::EXCLUDED_NOT_PROBED.to_string();
    }
    // Issue #2910 (D11): an unknown reading with its label, and its last
    // good reading when one stood in for it.
    if let Some(label) = r.label {
        if r.cached.is_some() {
            return format!("unknown, {label}, last {}", usage_figures(r, sep));
        }
        return match &r.note {
            Some(n) => format!("unknown, {label}, {n}"),
            None => format!("unknown, {label}"),
        };
    }
    if r.still_running {
        return "unknown, still running".to_string();
    }
    usage_figures(r, sep)
}

fn usage_figures(r: &Shown, sep: &str) -> String {
    let note = r
        .note
        .as_ref()
        .map_or_else(String::new, |n| format!(" {n}"));
    let week = |w: Option<f64>| w.map_or_else(|| "?".to_string(), |w| format!("{}%", pct(w)));
    let (session, w) = match r.reading {
        Reading::Measured { session, .. } => (r.session.unwrap_or(session), r.week),
        Reading::Exhausted { session, week: w } => {
            (session.or(r.session).unwrap_or(0.0), w.or(r.week))
        }
        Reading::Failed => return "failed".to_string(),
    };
    let origin = r
        .week_model
        .as_ref()
        .map_or_else(String::new, |m| format!("({m}){}", r.model_age(sep)));
    let extra = if sep == "," { &r.not_counted[..] } else { "" };
    format!(
        "s={}%{sep}w={}{origin}{}{extra}{note}",
        pct(session),
        week(w),
        r.age(sep)
    )
}

/// Issue #2218: what the rotate log says about an excluded profile, which
/// the cycle never probes or refreshes. Re-exported through `log::msg`.
pub mod excluded {
    use crate::commands::profile::name::ProfileName;

    /// Issue #2218: how the log shows an excluded live login's reading.
    pub const EXCLUDED_NOT_PROBED: &str = "excluded (not probed)";

    /// Issue #2218: `<root>/.auto-switch` cannot be read or is unsafe
    /// (another user's, or writable by group or others), so which logins
    /// are excluded is unknown and the cycle stops before measuring.
    pub const EXCLUDE_PAUSED: &str =
        "auto-switch config unreadable or unsafe; rotation paused, no profile probed";

    /// Issue #2218: the live login is excluded; the cycle swaps off it.
    pub fn excluded_moving_off(live: &ProfileName) -> String {
        format!("note: live profile {live} is excluded; moving off it")
    }

    /// Issue #2218: the live login is excluded and no profile can take it.
    pub fn alert_excluded_live(live: &ProfileName) -> String {
        format!("ALERT: live profile {live} is excluded; no eligible candidate")
    }

    /// Issue #2218 (S4): only `~/.claude.json` names the excluded live
    /// login, which may be stale, so it is not moved into that folder.
    pub fn alert_excluded_unproven(live: &ProfileName) -> String {
        format!(
            "ALERT: live profile {live} is excluded; not moved, as only ~/.claude.json names it"
        )
    }

    /// Issue #2218: the expired live login is excluded, so it is left as it
    /// is: a refresh would retire the token its other holders use.
    pub fn excluded_not_refreshed(live: &ProfileName) -> String {
        format!("refresh: live profile {live} is excluded; token not refreshed")
    }

    /// Issue #2218: a pin holds an excluded overflow profile live, so the
    /// held cycle runs no spend probe on it.
    pub fn pinned_excluded(name: &ProfileName) -> String {
        format!("skip: pinned profile {name} is excluded; spend not probed")
    }
}
