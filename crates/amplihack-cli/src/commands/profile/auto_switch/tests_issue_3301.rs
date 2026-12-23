//! Model observations survive unrelated updates without changing their age.

use super::state::{HostEntry, Ledger, State};
use super::usage::{self, ModelWeek, Reading, ReadingSource, Window};
use super::{Observation, RecordOutcome, Taken, record_taken_at, record_usage_at};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::probe_limits::ProbeMode;
use crate::commands::profile::usage_direct::Endpoints;
use crate::commands::profile::usage_parse::{UsageReport, UsageState, UsageWindow};
use crate::commands::profile::usage_source::{self, Plan, Source, SourceEnv};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::time::Duration;

const NOW: i64 = 1_793_534_400;
const RESET: i64 = NOW + 3600;

fn observation(models: &[(&str, f64, Option<i64>)]) -> Observation {
    let window = |label: &str, used_percentage, resets_at| UsageWindow {
        label: label.into(),
        used_percentage,
        resets_at,
        resets_text: None,
        observed_at: None,
    };
    Observation {
        profile: "spare".into(),
        account: "spare".into(),
        report: UsageReport {
            session: Some(window("session", 10.0, Some(NOW + 7200))),
            week_all: Some(window("all models", 20.0, Some(NOW + 86400))),
            week_models: models
                .iter()
                .map(|(label, pct, reset)| window(label, *pct, *reset))
                .collect(),
            ..UsageReport::empty(UsageState::Ok)
        },
    }
}

fn state() -> (tempfile::TempDir, State) {
    let tmp = tempfile::tempdir().unwrap();
    fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o700)).unwrap();
    fs::create_dir(tmp.path().join("spare")).unwrap();
    let state = State::new(tmp.path()).unwrap();
    state.ensure().unwrap();
    (tmp, state)
}

fn passive(state: &State, now: i64) -> crate::commands::profile::usage_cmd::Probe {
    let plan = Plan {
        creds_dir: state.root.join("spare"),
        passive: Some(ProfileName::parse("spare").unwrap()),
        allow_refresh: false,
        overflow: false,
    };
    let env = SourceEnv {
        mode: ProbeMode::Ordered,
        passive_max_age: 86400,
        spend_probe: false,
        kept: true,
        endpoints: Endpoints::resolve(None, None).0,
        timeout: Duration::from_secs(5),
    };
    usage_source::read(&env, &plan, &state.root, now, |_| {
        panic!("stored reading expected")
    })
}

#[test]
fn issue_3301_recorded_models_survive_passive_reads_and_expire_at_reset() {
    let (_tmp, state) = state();
    record_usage_at(
        &state.root,
        &[observation(&[("Fable", 100.0, Some(RESET))])],
        NOW,
    )
    .unwrap();
    let first = passive(&state, NOW + 1);
    assert_eq!(first.source, Some(Source::Passive));
    assert_eq!(first.report.state, UsageState::WeeklyExhausted);
    assert_eq!(first.report.week_models[0].used_percentage, 100.0);
    assert_eq!(first.report.week_models[0].observed_at, Some(NOW));
    let bytes = fs::read(state.dir.join("usage.json")).unwrap();
    let second = passive(&state, NOW + 2);
    assert_eq!(second.report.week_models, first.report.week_models);
    assert_eq!(fs::read(state.dir.join("usage.json")).unwrap(), bytes);

    // An unrelated direct observation updates the session and all-models week.
    record_usage_at(&state.root, &[observation(&[])], NOW + 10).unwrap();
    let retained = passive(&state, RESET - 1);
    assert_eq!(retained.report.week_models, first.report.week_models);
    assert_eq!(retained.report.observed_at, Some(NOW + 10));
    assert!(passive(&state, RESET).report.week_models.is_empty());
    assert_eq!(passive(&state, RESET).report.state, UsageState::Ok);
}

#[test]
fn issue_3301_models_update_individually_and_need_a_future_reset_for_retention() {
    let (_tmp, state) = state();
    record_usage_at(
        &state.root,
        &[observation(&[
            ("Fable", 100.0, Some(RESET)),
            ("Sonnet", 30.0, Some(RESET)),
        ])],
        NOW,
    )
    .unwrap();
    record_usage_at(
        &state.root,
        &[observation(&[("Sonnet", 15.0, Some(RESET))])],
        NOW + 10,
    )
    .unwrap();
    let p = passive(&state, NOW + 11);
    assert_eq!(p.report.week_models.len(), 2);
    assert_eq!(p.report.week_models[0].label, "Fable");
    assert_eq!(p.report.week_models[0].observed_at, Some(NOW));
    assert_eq!(p.report.week_models[1].used_percentage, 15.0);
    assert_eq!(p.report.week_models[1].observed_at, Some(NOW + 10));
    record_usage_at(
        &state.root,
        &[observation(&[
            ("Fable", 0.0, None),
            ("Sonnet", 0.0, Some(NOW + 20)),
        ])],
        NOW + 20,
    )
    .unwrap();
    assert_eq!(
        passive(&state, NOW + 21).report.week_models,
        p.report.week_models[..1]
    );
    assert!(passive(&state, RESET).report.week_models.is_empty());
}

#[test]
fn resetless_read_keeps_the_dated_model_for_the_next_aggregate_read() {
    let (_tmp, state) = state();
    let dated = observation(&[("Fable", 98.0, Some(RESET))]);
    record_usage_at(&state.root, &[dated], NOW).unwrap();
    let resetless = observation(&[("Fable", 99.0, None)]);
    record_usage_at(&state.root, &[resetless], NOW + 1).unwrap();
    record_usage_at(&state.root, &[observation(&[])], NOW + 2).unwrap();

    let retained = passive(&state, RESET - 1);
    let model = &retained.report.week_models[0];
    assert_eq!(model.label, "Fable");
    assert_eq!(model.used_percentage, 99.0);
    assert_eq!(model.observed_at, Some(NOW));
    assert_eq!(model.resets_at, Some(RESET));
    assert!(passive(&state, RESET).report.week_models.is_empty());
}

#[test]
fn issue_3301_account_change_does_not_record_model_figures() {
    let (_tmp, state) = state();
    let mut ledger = Ledger {
        version: 1,
        ..Ledger::default()
    };
    ledger.hosts.insert(
        "spare".into(),
        HostEntry {
            live: "other".into(),
            swapped_at: NOW - 1000,
            pre_swap_fingerprint: None,
        },
    );
    state.save_ledger(&ledger).unwrap();
    let result = record_usage_at(
        &state.root,
        &[observation(&[("Fable", 100.0, Some(RESET))])],
        NOW,
    )
    .unwrap();
    assert_eq!(
        result,
        RecordOutcome::Recorded {
            written: vec![],
            moved: vec!["spare".into()]
        }
    );
    assert!(state.try_load_usage().unwrap().accounts.is_empty());
}

#[test]
fn issue_3301_statusline_merge_preserves_each_models_observation_time() {
    let old = Reading {
        five_hour: None,
        seven_day: Some(Window {
            used_percentage: 20.0,
            resets_at: NOW + 86400,
        }),
        observed_at: NOW,
        source: ReadingSource::Statusline,
        week_models: vec![ModelWeek {
            label: "Fable".into(),
            used_percentage: 100.0,
            resets_at: Some(RESET),
            observed_at: NOW,
            login: None,
            all_models: None,
        }],
    };
    let raw = serde_json::json!({"rate_limits": {
        "seven_day": {"used_percentage": 21.0, "resets_at": NOW + 86400},
    }});
    let limits =
        usage::parse_statusline_input(&serde_json::to_vec(&raw).unwrap(), NOW + 10).unwrap();
    let merged = usage::merge(Some(&old), usage::reading_from(&limits, NOW + 10));
    assert_eq!(merged.week_models, old.week_models);
    assert_eq!(merged.observed_at, NOW + 10);
    let expired = usage::merge(Some(&merged), usage::reading_from(&limits, RESET));
    assert!(expired.week_models.is_empty());
}

/// Issue #4031: only the model weeks observed before the given time go, and
/// the login's other stored figures stay.
#[test]
fn issue_4031_model_weeks_from_before_a_reset_are_removed() {
    let (_tmp, state) = state();
    for (at, model) in [(NOW, "Fable"), (NOW + 60, "Opus")] {
        let seen = [observation(&[(model, 60.0, Some(RESET))])];
        record_usage_at(&state.root, &seen, at).unwrap();
    }
    let forget = |before| super::forget_model_weeks(&state.root, "spare", before).unwrap();
    assert!(forget(NOW + 60));
    let file = state.try_load_usage().unwrap();
    let left = &file.accounts["spare"];
    let labels: Vec<_> = left.week_models.iter().map(|w| w.label.as_str()).collect();
    assert_eq!(labels, ["Opus"]);
    assert!(left.seven_day.is_some(), "the all-models week stays");
    assert!(!forget(NOW + 60), "nothing left to remove");
}

/// Issue #3431: a `/usage` text answer older than the stored reading does not
/// become the newest one. The stored windows that are still open stay with
/// their own time and source; one whose reset has passed is replaced.
#[test]
fn issue_3431_an_old_text_answer_does_not_replace_open_stored_windows() {
    let (_tmp, state) = state();
    let reading = |session: (f64, i64), week: f64| {
        let mut o = observation(&[]);
        let w = o.report.session.as_mut().unwrap();
        (w.used_percentage, w.resets_at) = (session.0, Some(session.1));
        o.report.week_all.as_mut().unwrap().used_percentage = week;
        o
    };
    let direct = Taken {
        direct: true,
        ..Taken::default()
    };
    let first = reading((60.0, NOW + 7200), 40.0);
    record_taken_at(&state.root, [(&first, direct)], NOW).unwrap();
    let stored = || state.load_usage_or_warn().accounts["spare"].clone();
    let figures = |r: &Reading| {
        let used = |w: Option<Window>| w.map(|w| w.used_percentage);
        (used(r.five_hour), used(r.seven_day))
    };

    // Both windows are open: nothing of the old answer is stored.
    let old = reading((34.0, NOW + 7200), 38.0);
    record_usage_at(&state.root, &[old], NOW + 60).unwrap();
    let kept = stored();
    assert_eq!(figures(&kept), (Some(60.0), Some(40.0)));
    assert_eq!(kept.observed_at, NOW);
    assert_eq!(kept.source, ReadingSource::Direct);

    // The stored session has ended: an answer from that window gives nothing.
    let ended = reading((34.0, NOW + 7200), 38.0);
    record_usage_at(&state.root, &[ended], NOW + 7250).unwrap();
    assert_eq!(stored(), kept);

    // An answer with the next session gives that one. The open week stays.
    let next = reading((5.0, NOW + 7200 + 18_000), 38.0);
    record_usage_at(&state.root, &[next], NOW + 7300).unwrap();
    let kept = stored();
    assert_eq!(figures(&kept), (Some(5.0), Some(40.0)));
    assert_eq!(kept.observed_at, NOW + 7300);

    // An answer that is not old is stored whole, as before.
    let newer = reading((6.0, NOW + 7200 + 18_000), 41.0);
    record_usage_at(&state.root, &[newer], NOW + 7400).unwrap();
    let kept = stored();
    assert_eq!(figures(&kept), (Some(6.0), Some(41.0)));
    assert_eq!(kept.observed_at, NOW + 7400);
    assert_eq!(kept.source, ReadingSource::Statusline);
}
