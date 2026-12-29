//! High-use evidence for a failed-probe swap during the post-swap hold, and
//! for a failed live re-read (issue #3489, `live_failed_reread.rs`).

use super::super::fresh::live::{Point, Series, Window, projected, window};
use super::super::ledger::high_water::HighWater;
use super::super::settings::Settings;
use crate::commands::profile::name::ProfileName;
use std::fmt;

#[derive(Debug, Clone, PartialEq)]
pub(in crate::commands::profile::rotate) enum Evidence {
    Level {
        window: &'static str,
        used: f64,
        threshold: u8,
        age: Option<i64>,
        resets_at: Option<i64>,
    },
    Projection {
        first: f64,
        last: f64,
        threshold: u8,
        span: i64,
        age: i64,
        crossing_in: f64,
        horizon: i64,
    },
}

impl fmt::Display for Evidence {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Level {
                window,
                used,
                threshold,
                age,
                resets_at,
            } => {
                let source = if age.is_some() {
                    "last reading"
                } else {
                    "peak"
                };
                write!(
                    f,
                    "high use: {window} {source} {used}% (threshold {threshold}%"
                )?;
                if let Some(age) = age {
                    write!(f, ", age {age}s")?;
                }
                if let Some(reset) = resets_at {
                    write!(f, ", reset epoch {reset}")?;
                }
                write!(f, ")")
            }
            Self::Projection {
                first,
                last,
                threshold,
                span,
                age,
                crossing_in,
                horizon,
            } => write!(
                f,
                "high use: session rose {first}% to {last}% over {span}s \
                 (last reading age {age}s, threshold {threshold}% projected \
                 {crossing_in:.1}s after last reading, horizon {horizon}s)"
            ),
        }
    }
}

/// The high-use evidence for live login `name` after the swap at
/// `swapped_at`, with the projection bounded by the end of the hold.
pub(in crate::commands::profile::rotate) fn known_high(
    series: &Series,
    high_water: &HighWater,
    name: &ProfileName,
    swapped_at: i64,
    now: i64,
    settings: &Settings,
) -> Option<Evidence> {
    let hold = i64::try_from(settings.hold).unwrap_or(i64::MAX);
    known_high_by(
        series,
        high_water,
        name,
        swapped_at,
        swapped_at.saturating_add(hold),
        now,
        settings,
    )
}

/// The high-use evidence for live login `name` from the readings taken after
/// `since` and up to `now`, with the projection bounded by `deadline`.
/// [`known_high`] passes the swap time and the end of the hold. A projection
/// must cross before `deadline`.
pub(in crate::commands::profile::rotate) fn known_high_by(
    series: &Series,
    high_water: &HighWater,
    name: &ProfileName,
    since: i64,
    deadline: i64,
    now: i64,
    settings: &Settings,
) -> Option<Evidence> {
    let ends = (deadline, false);
    evidence(series, high_water, name, since, ends, now, settings)
}

/// [`known_high_by`] for a failed live re-read (issue #3489), which passes
/// the last swap, or no lower bound, and the cycle's clock plus the
/// look-ahead. A projection that reaches `session_at` exactly at `through`
/// counts, as it does after a good reading; a window reset there does not
/// (issue #4151).
pub(in crate::commands::profile::rotate) fn known_high_through(
    series: &Series,
    high_water: &HighWater,
    name: &ProfileName,
    since: i64,
    through: i64,
    now: i64,
    settings: &Settings,
) -> Option<Evidence> {
    let ends = (through, true);
    evidence(series, high_water, name, since, ends, now, settings)
}

/// The evidence of [`known_high_by`]; `ends` is the projection's end and
/// whether a crossing exactly there counts.
fn evidence(
    series: &Series,
    high_water: &HighWater,
    name: &ProfileName,
    since: i64,
    ends: (i64, bool),
    now: i64,
    settings: &Settings,
) -> Option<Evidence> {
    if since > now {
        return None;
    }
    let post_swap = |at| since < at && at <= now;
    let level = |window, used, threshold, age, resets_at| {
        (f64::is_finite(used) && used >= f64::from(threshold)).then_some(Evidence::Level {
            window,
            used,
            threshold,
            age,
            resets_at,
        })
    };
    let accepted = series.accepted(name).filter(|h| post_swap(h.at));
    if let Some(h) = accepted {
        let age = now.saturating_sub(h.at);
        let session = Point {
            at: h.at,
            session: h.session,
            resets: h.resets,
            ..Point::default()
        };
        if session.open_at(now)
            && let Some(evidence) = level(
                "session",
                h.session,
                settings.session_at,
                Some(age),
                h.resets,
            )
        {
            return Some(evidence);
        }
        // A known weekly reset bounds its reading independently. With no
        // weekly reset time, keep the existing age limit for held readings.
        let week_deadline = h.week_resets.unwrap_or_else(|| session.latest_reset());
        if now < week_deadline
            && let Some(evidence) =
                level("week", h.week, settings.week_at, Some(age), h.week_resets)
        {
            return Some(evidence);
        }
    }
    let peaks = high_water.applicable(
        name.as_str(),
        accepted.and_then(|h| h.resets),
        accepted.and_then(|h| h.week_resets),
        now,
    );
    peaks
        .session
        .and_then(|p| {
            level(
                "session",
                p.used,
                settings.session_at,
                None,
                Some(p.resets_at),
            )
        })
        .or_else(|| {
            let p = peaks.week?;
            level("week", p.used, settings.week_at, None, Some(p.resets_at))
        })
        .or_else(|| {
            let min_span = i64::try_from(settings.interval).unwrap_or(i64::MAX);
            projection(
                series.after_swap(name, since),
                settings.session_at,
                min_span,
                ends,
                now,
            )
        })
}

/// The trend comes from actual session observations at least one configured
/// interval apart in one still-open window.
/// The projection begins at the last reading and ends at the earliest
/// applicable deadline, even if a reading gave no reset time. A window's
/// reset is never reached; `ends` says whether the caller's end is.
fn projection(
    mut points: impl Iterator<Item = Point>,
    threshold: u8,
    min_span: i64,
    (ends, through): (i64, bool),
    now: i64,
) -> Option<Evidence> {
    let last = points.next().filter(|p| p.at <= now && p.open_at(now))?;
    let mut first = last;
    let mut reset = last.resets;
    let mut deadline = last.latest_reset();
    for point in std::iter::once(last).chain(points) {
        if !point.open_at(now)
            || matches!(window(reset, point.resets), Window::Earlier | Window::Later)
        {
            break;
        }
        reset = reset.or(point.resets);
        deadline = deadline.min(point.latest_reset());
        if let Some(r) = point.resets {
            deadline = deadline.min(r);
        }
        first = point;
    }
    let span = last.observation_span(&first, min_span)?;
    let rise = last.session - first.session;
    if !rise.is_finite() || rise <= 0.0 || last.session >= f64::from(threshold) {
        return None;
    }
    let horizon = ends.min(deadline).saturating_sub(last.at);
    let crossing_in = (f64::from(threshold) - last.session) * span as f64 / rise;
    // The test a good reading takes (`live_fresh.rs`): projected use there.
    let at_end = through
        && ends < deadline
        && projected(
            last.session,
            rise / span as f64,
            horizon.max(0).unsigned_abs(),
        ) >= f64::from(threshold);
    (crossing_in < horizon as f64 || at_end).then_some(Evidence::Projection {
        first: first.session,
        last: last.session,
        threshold,
        span,
        age: now.saturating_sub(last.at),
        crossing_in,
        horizon,
    })
}
