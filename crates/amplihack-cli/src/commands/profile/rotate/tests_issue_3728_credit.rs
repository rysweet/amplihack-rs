//! Issue #3728: the credit-login rules on their own (`overflow_credit.rs`).
//! A credit login with a model week at or above `--week-at` does not take
//! the work unless that model is named; a live credit login at a threshold,
//! or projected to reach `--session-at`, is to be left; a failed live reading
//! is left to the failed-probe rules. Readings are built in the test; no
//! clock, file or login is read.

use super::super::super::decide::{Measured, Probed, Reading};
use super::super::super::settings::{ModelSet, Settings};
use super::{Trigger, below, takes, trigger};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::reporter;
use crate::commands::profile::usage_parse::{UsageReport, UsageState, UsageWindow};

const T: i64 = 1_900_000_000;

fn window(label: &str, used: f64) -> UsageWindow {
    UsageWindow {
        label: label.into(),
        used_percentage: used,
        resets_at: Some(T + 3_600),
        resets_text: None,
        observed_at: None,
    }
}

fn probe(session: f64, week: f64, fable: Option<f64>) -> Probed {
    let mut r = UsageReport::empty(UsageState::Ok);
    r.session = Some(window("session", session));
    r.week_all = Some(window("all models", week));
    r.week_models = fable.map(|u| window("Fable", u)).into_iter().collect();
    Probed::from_report(&r)
}

fn settings() -> Settings {
    Settings {
        session_at: 90,
        week_at: 95,
        ..reporter()
    }
}

fn credit(p: &Probed) -> Measured {
    Measured::new(ProfileName::parse("credit-a").unwrap(), p)
}

#[test]
fn a_spent_model_week_keeps_a_credit_login_from_taking_the_work() {
    let s = settings();
    assert!(!takes(&s, &credit(&probe(25.0, 40.0, Some(100.0)))));
    assert!(!takes(&s, &credit(&probe(25.0, 40.0, Some(95.0)))));
    assert!(takes(&s, &credit(&probe(25.0, 40.0, Some(94.0)))));
    assert!(takes(&s, &credit(&probe(25.0, 40.0, None))));
}

#[test]
fn a_named_model_does_not_keep_a_credit_login_out() {
    let s = Settings {
        overflow_ignores_model_week: ModelSet::of(&["fable"]),
        ..settings()
    };
    assert!(takes(&s, &credit(&probe(25.0, 40.0, Some(100.0)))));
}

#[test]
fn below_reads_the_session_against_session_at() {
    let s = settings();
    assert!(below(&s, &credit(&probe(89.0, 40.0, None))));
    assert!(!below(&s, &credit(&probe(90.0, 40.0, None))));
}

#[test]
fn a_live_credit_login_at_a_threshold_is_to_be_left() {
    let s = settings();
    let at = |p: &Probed| trigger(&s, p, None);
    assert_eq!(at(&probe(90.0, 40.0, None)), Some(Trigger::Threshold));
    assert_eq!(at(&probe(20.0, 95.0, None)), Some(Trigger::Threshold));
    assert_eq!(
        at(&probe(20.0, 40.0, Some(100.0))),
        Some(Trigger::Threshold)
    );
    assert_eq!(at(&probe(20.0, 40.0, None)), None);
}

#[test]
fn a_projected_session_at_session_at_is_to_be_left() {
    let s = settings();
    let p = probe(60.0, 40.0, None);
    assert_eq!(trigger(&s, &p, Some(90.0)), Some(Trigger::Projected));
    assert_eq!(trigger(&s, &p, Some(89.0)), None);
}

#[test]
fn a_failed_live_reading_is_left_to_the_failed_probe_rules() {
    let s = settings();
    let failed = Probed::failed();
    assert_eq!(failed.reading, Reading::Failed);
    assert_eq!(trigger(&s, &failed, Some(100.0)), None);
}
