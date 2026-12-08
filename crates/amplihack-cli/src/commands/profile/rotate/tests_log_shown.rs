//! The cycle line's figures for a labelled failure (issue #2910, D11):
//! wired from `log_shown.rs`.

use super::*;
use crate::commands::profile::rotate::measure::ProbeLabel;

#[test]
fn labelled_failure_shows_prior_figures_through_the_freshness_limit() {
    let at = 1_800_000_000;
    let label = ProbeLabel::Http429.as_str();
    let previous = Reading::Measured {
        session: 51.0,
        week: 80.0,
    };
    let failed = Probed::failed();
    let mut shown = Shown::of(&failed);
    annotate_failure(
        &mut shown,
        label,
        Some((at, Shown::from_reading(previous))),
        at + MAX_READING_AGE_SECS,
        MAX_READING_AGE_SECS,
    );
    assert_eq!(shown.label, Some(label));
    assert_eq!(shown.cached, Some(MAX_READING_AGE_SECS as u64));
    assert_eq!((shown.session, shown.week), (Some(51.0), Some(80.0)));
    assert_eq!(failed.reading, Reading::Failed);
    assert_eq!(failed.observed_at, None);

    annotate_failure(
        &mut shown,
        label,
        Some((at, Shown::from_reading(previous))),
        at + MAX_READING_AGE_SECS + 1,
        MAX_READING_AGE_SECS,
    );
    assert_eq!(shown.label, Some(label));
    assert_eq!(shown.cached, None);
    assert_eq!((shown.session, shown.week), (None, None));
}
