//! Issue #3645: target selection leaves out a login whose latest probe
//! failed on authentication until a later probe reads it, and counts a
//! reading older than the governor's age limit as no reading.

use super::candidate::{self, Pool, Targets};
use super::config::Config;
use super::rerun::nested_candidate;
use super::state::{CREDS, Ledger, State};
use super::usage::{Reading, ReadingSource, Window};
use super::{Observation, record_usage_at};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::usage_parse::{UsageReport, UsageState, UsageWindow};
use crate::test_support::{EnvGuard, env_lock};
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;

const HOUR: i64 = 3600;
const DAY: i64 = 86_400;
/// `governor.max_reading_age_secs` at its default.
const MAX_AGE: u64 = 3600;

fn n(s: &str) -> ProfileName {
    ProfileName::parse(s).unwrap()
}

fn window(pct: f64, resets_at: i64) -> Option<Window> {
    Some(Window {
        used_percentage: pct,
        resets_at,
    })
}

/// A reading with both windows, observed `age` seconds before `now`.
fn reading(five: f64, seven: f64, age: i64, now: i64) -> Reading {
    Reading {
        five_hour: window(five, now + 4 * HOUR),
        seven_day: window(seven, now + 3 * DAY),
        week_models: Vec::new(),
        observed_at: now - age,
        source: ReadingSource::Statusline,
    }
}

/// The login of the report: 0% of the week, no session window, observed
/// four days ago.
fn four_days_old_empty_week(now: i64) -> Reading {
    Reading {
        five_hour: None,
        seven_day: window(0.0, now + 3 * DAY),
        week_models: Vec::new(),
        observed_at: now - 4 * DAY,
        source: ReadingSource::Direct,
    }
}

/// The plan-to-plan choice of a session in `current`, on the view.
fn pick(
    profiles: &[ProfileName],
    readings: &BTreeMap<String, Reading>,
    failed: &BTreeMap<String, i64>,
    current: &str,
    now: i64,
) -> Option<String> {
    let all = Pool {
        profiles,
        readings,
        threshold: 90,
        exclude: &[],
        now,
    };
    let targets = Targets::of(&all, current, failed, MAX_AGE, None);
    candidate::select(&targets.pool(&all), current, |_| true).map(|p| p.to_string())
}

const NOW: i64 = 1_760_000_000;

#[test]
fn a_login_with_a_failed_authentication_probe_is_not_a_target() {
    let profiles = vec![n("work"), n("spare"), n("stale")];
    let mut readings = BTreeMap::new();
    readings.insert("work".to_string(), reading(10.0, 95.0, 30, NOW));
    readings.insert("spare".to_string(), reading(100.0, 40.0, 30, NOW));
    readings.insert("stale".to_string(), four_days_old_empty_week(NOW));
    let failed = BTreeMap::from([("stale".to_string(), NOW - 60)]);
    assert_eq!(pick(&profiles, &readings, &failed, "work", NOW), None);

    // With no other login at all, the result is the one for no room.
    let alone = vec![n("work"), n("stale")];
    readings.remove("spare");
    assert_eq!(pick(&alone, &readings, &failed, "work", NOW), None);
}

#[test]
fn the_same_login_after_a_successful_probe_is_a_target_again() {
    let profiles = vec![n("work"), n("spare"), n("stale")];
    let mut readings = BTreeMap::new();
    readings.insert("work".to_string(), reading(10.0, 95.0, 30, NOW));
    readings.insert("spare".to_string(), reading(100.0, 40.0, 30, NOW));
    readings.insert("stale".to_string(), four_days_old_empty_week(NOW));
    let failed = BTreeMap::from([("stale".to_string(), NOW - 60)]);
    assert_eq!(pick(&profiles, &readings, &failed, "work", NOW), None);

    // The probe now reads the login: it is off the record and current.
    readings.insert("stale".to_string(), reading(5.0, 20.0, 10, NOW));
    assert_eq!(
        pick(&profiles, &readings, &BTreeMap::new(), "work", NOW).as_deref(),
        Some("stale")
    );
}

#[test]
fn a_reading_older_than_the_age_limit_ranks_after_a_current_reading_with_more_use() {
    let profiles = vec![n("work"), n("busy"), n("old")];
    let mut readings = BTreeMap::new();
    readings.insert("work".to_string(), reading(95.0, 50.0, 30, NOW));
    readings.insert("busy".to_string(), reading(70.0, 80.0, 30, NOW));
    readings.insert("old".to_string(), four_days_old_empty_week(NOW));
    let none = BTreeMap::new();
    assert_eq!(
        pick(&profiles, &readings, &none, "work", NOW).as_deref(),
        Some("busy")
    );

    // Just past the limit is past it; at the limit it still counts.
    let just = |age: i64| reading(0.0, 0.0, age, NOW);
    readings.insert("old".to_string(), just(MAX_AGE as i64 + 1));
    assert_eq!(
        pick(&profiles, &readings, &none, "work", NOW).as_deref(),
        Some("busy")
    );
    readings.insert("old".to_string(), just(MAX_AGE as i64));
    assert_eq!(
        pick(&profiles, &readings, &none, "work", NOW).as_deref(),
        Some("old")
    );
    // A reading dated after now is not current either.
    readings.insert("old".to_string(), just(-60));
    assert_eq!(
        pick(&profiles, &readings, &none, "work", NOW).as_deref(),
        Some("busy")
    );

    // With no current reading under the threshold, the old one is chosen,
    // as a login with no reading is.
    readings.insert("busy".to_string(), reading(70.0, 95.0, 30, NOW));
    readings.insert("old".to_string(), four_days_old_empty_week(NOW));
    assert_eq!(
        pick(&profiles, &readings, &none, "work", NOW).as_deref(),
        Some("old")
    );
}

#[test]
fn an_old_reading_at_the_threshold_with_its_reset_ahead_stays_out() {
    let profiles = vec![n("work"), n("full")];
    let mut readings = BTreeMap::new();
    readings.insert("work".to_string(), reading(95.0, 50.0, 30, NOW));
    readings.insert("full".to_string(), reading(20.0, 100.0, 4 * DAY, NOW));
    assert_eq!(
        pick(&profiles, &readings, &BTreeMap::new(), "work", NOW),
        None
    );
}

#[test]
fn current_readings_rank_as_before() {
    let profiles = vec![n("work"), n("a"), n("b"), n("c"), n("unread")];
    let mut readings = BTreeMap::new();
    readings.insert("work".to_string(), reading(95.0, 50.0, 30, NOW));
    readings.insert("a".to_string(), reading(60.0, 30.0, 30, NOW));
    readings.insert("b".to_string(), reading(20.0, 40.0, MAX_AGE as i64, NOW));
    readings.insert("c".to_string(), reading(92.0, 10.0, 30, NOW));
    let all = Pool {
        profiles: &profiles,
        readings: &readings,
        threshold: 90,
        exclude: &[],
        now: NOW,
    };
    let before = candidate::select(&all, "work", |_| true).cloned();
    assert_eq!(before.as_ref().map(ProfileName::as_str), Some("b"));
    for current in ["work", "a", "b", "c"] {
        assert_eq!(
            pick(&profiles, &readings, &BTreeMap::new(), current, NOW),
            candidate::select(&all, current, |_| true).map(|p| p.to_string()),
            "from {current}"
        );
    }
}

// --- The recorder and one switch --------------------------------------------

fn private_root() -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o700)).unwrap();
    tmp
}

fn read_ok(session: f64, week: f64, now: i64) -> UsageReport {
    let w = |pct, resets_at| UsageWindow {
        label: String::new(),
        used_percentage: pct,
        resets_at: Some(resets_at),
        resets_text: None,
        observed_at: None,
    };
    UsageReport {
        session: Some(w(session, now + 4 * HOUR)),
        week_all: Some(w(week, now + 3 * DAY)),
        ..UsageReport::empty(UsageState::Ok)
    }
}

fn observe(profile: &str, report: UsageReport) -> Observation {
    Observation {
        profile: profile.into(),
        account: profile.into(),
        report,
    }
}

#[test]
fn a_failed_probe_is_recorded_and_a_later_read_clears_it() {
    let tmp = private_root();
    fs::create_dir(tmp.path().join("stale")).unwrap();
    let state = State::new(tmp.path()).unwrap();
    state.ensure().unwrap();
    let now = super::fsx::now();
    let failed = observe("stale", UsageReport::empty(UsageState::NotLoggedIn));
    record_usage_at(tmp.path(), &[failed], now - 60).unwrap();
    assert_eq!(
        state.try_load_probe_failed().unwrap().accounts,
        BTreeMap::from([("stale".to_string(), now - 60)])
    );
    assert!(
        state.try_load_usage().unwrap().accounts.is_empty(),
        "a failed probe is no reading"
    );

    record_usage_at(
        tmp.path(),
        &[observe("stale", read_ok(5.0, 20.0, now))],
        now,
    )
    .unwrap();
    assert!(state.try_load_probe_failed().unwrap().accounts.is_empty());
    assert!(
        state
            .try_load_usage()
            .unwrap()
            .accounts
            .contains_key("stale")
    );
}

/// One start under the agent step's rerun (`nested_candidate`): the named
/// login is over the threshold, the only other logins are full, and the
/// login of the report has a four-day-old 0% week and a failed probe.
#[test]
fn a_start_over_the_threshold_is_not_moved_to_a_login_that_failed_its_probe() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let _env = EnvGuard::unset([
        "AMPLIHACK_ROTATE_OVERFLOW_WAIT",
        "AMPLIHACK_ROTATE_OVERFLOW_UNKNOWN_RESET",
        "AMPLIHACK_ROTATE_SESSION_AT",
        "AMPLIHACK_ROTATE_WEEK_AT",
    ]);
    let tmp = private_root();
    for p in ["work", "spare", "stale"] {
        let dir = tmp.path().join(p);
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join(CREDS), "x").unwrap();
    }
    let state = State::new(tmp.path()).unwrap();
    state.ensure().unwrap();
    let profiles = vec![n("work"), n("spare"), n("stale")];
    let now = super::fsx::now();
    let cfg = Config {
        enabled: true,
        threshold: 90,
        exclude: Vec::new(),
        overflow: Vec::new(),
        kind: Default::default(),
        exclude_file: None,
    };
    let mut readings = BTreeMap::new();
    readings.insert("work".to_string(), reading(10.0, 95.0, 30, now));
    readings.insert("spare".to_string(), reading(100.0, 40.0, 30, now));
    readings.insert("stale".to_string(), four_days_old_empty_week(now));
    let choose = |readings: &BTreeMap<String, Reading>| {
        nested_candidate(
            &state,
            &Ledger::default(),
            &profiles,
            readings,
            &cfg,
            "work",
            &["work".to_string()],
        )
        .map(|p| p.profile.to_string())
    };

    let failed = observe("stale", UsageReport::empty(UsageState::NotLoggedIn));
    record_usage_at(tmp.path(), &[failed], now).unwrap();
    assert_eq!(choose(&readings), None);

    // The login is signed in again and a probe reads it.
    record_usage_at(
        tmp.path(),
        &[observe("stale", read_ok(5.0, 20.0, now))],
        now,
    )
    .unwrap();
    let readings =
        state
            .try_load_usage()
            .unwrap()
            .accounts
            .into_iter()
            .fold(readings, |mut all, (k, v)| {
                all.insert(k, v);
                all
            });
    assert_eq!(choose(&readings).as_deref(), Some("stale"));
}

/// The credit-login choice of a session in `current`, on the view, with
/// `blocked` the credit logins with a standing spend block.
fn pick_overflow(
    profiles: &[ProfileName],
    readings: &BTreeMap<String, Reading>,
    failed: &BTreeMap<String, i64>,
    order: &[ProfileName],
    blocked: &[String],
    current: &str,
) -> Option<String> {
    use super::candidate::OverflowPool;
    use crate::commands::profile::overflow::Gate;
    let all = Pool {
        profiles,
        readings,
        threshold: 90,
        exclude: &[],
        now: NOW,
    };
    let gate = Gate {
        wait: 1800,
        unknown_reset: false,
        session_at: 85,
        week_at: 90,
    };
    let targets = Targets::of(&all, current, failed, MAX_AGE, Some(&gate));
    let ov = OverflowPool {
        order,
        blocked,
        gate: Some(gate),
        platform: None,
        not_plan: &[],
        no_login: &[],
        kinds_unknown: false,
    };
    candidate::select_with_overflow(&targets.pool(&all), &ov, current, |_| true)
        .map(|p| p.to_string())
}

#[test]
fn a_credit_login_with_a_failed_probe_is_not_a_target_and_a_spend_block_still_holds() {
    let profiles = vec![n("work"), n("spare"), n("cred"), n("cred2")];
    let order = vec![n("cred"), n("cred2")];
    let mut readings = BTreeMap::new();
    // Every plan login is out until after the gate's wait.
    readings.insert("work".to_string(), reading(100.0, 50.0, 30, NOW));
    readings.insert("spare".to_string(), reading(100.0, 50.0, 30, NOW));
    // A credit login's own plan reading plays no part, current or old.
    readings.insert("cred".to_string(), reading(100.0, 100.0, 30, NOW));
    readings.insert("cred2".to_string(), four_days_old_empty_week(NOW));
    let none = BTreeMap::new();
    let cred_failed = BTreeMap::from([("cred".to_string(), NOW - 60)]);

    assert_eq!(
        pick_overflow(&profiles, &readings, &none, &order, &[], "work").as_deref(),
        Some("cred")
    );
    // A failed probe on the first credit login moves the choice to the next.
    assert_eq!(
        pick_overflow(&profiles, &readings, &cred_failed, &order, &[], "work").as_deref(),
        Some("cred2")
    );
    // The next one has a standing spend block: no credit login is a target.
    let cred2_blocked = vec!["cred2".to_string()];
    assert_eq!(
        pick_overflow(
            &profiles,
            &readings,
            &cred_failed,
            &order,
            &cred2_blocked,
            "work"
        ),
        None
    );
    // A block on the first and a failed probe on the second: none either.
    let cred_blocked = vec!["cred".to_string()];
    let cred2_failed = BTreeMap::from([("cred2".to_string(), NOW - 60)]);
    assert_eq!(
        pick_overflow(
            &profiles,
            &readings,
            &cred2_failed,
            &order,
            &cred_blocked,
            "work"
        ),
        None
    );
    // Once a probe reads the first login and its block ends, it is a target again.
    assert_eq!(
        pick_overflow(&profiles, &readings, &cred2_failed, &order, &[], "work").as_deref(),
        Some("cred")
    );
}

// --- Review round 5 ---------------------------------------------------------

fn lend(state: &State, host: &str, lent: &str) {
    let mut ledger = state.load_ledger().unwrap();
    ledger.hosts.insert(
        host.to_string(),
        super::state::HostEntry {
            live: lent.to_string(),
            swapped_at: 0,
            pre_swap_fingerprint: None,
        },
    );
    state.save_ledger(&ledger).unwrap();
}

/// A login lent to another directory leaves its own directory without a
/// login, so its own row reads `not_logged_in`. That says nothing about the
/// login, which is in use in the host directory: it is never recorded as
/// failed, whatever the order of the rows, and whether the host's row read
/// the login, failed for another cause (no observation), or came first.
#[test]
fn a_lent_out_login_is_never_recorded_as_failed_from_its_own_directory() {
    let now = super::fsx::now();
    // The host sorts before and after the lent login.
    for (host, lent) in [("a", "b"), ("z", "b")] {
        let host_read = Observation {
            profile: host.into(),
            account: lent.into(),
            report: read_ok(5.0, 20.0, now),
        };
        let own_row = observe(lent, UsageReport::empty(UsageState::NotLoggedIn));
        for batch in [
            vec![own_row.clone(), host_read.clone()],
            vec![host_read.clone(), own_row.clone()],
            // The host's probe failed for a cause that is not recorded.
            vec![own_row.clone()],
        ] {
            let tmp = private_root();
            for p in [host, lent] {
                fs::create_dir(tmp.path().join(p)).unwrap();
            }
            let state = State::new(tmp.path()).unwrap();
            state.ensure().unwrap();
            lend(&state, host, lent);
            record_usage_at(tmp.path(), &batch, now).unwrap();
            assert!(
                state.try_load_probe_failed().unwrap().accounts.is_empty(),
                "{host} hosts {lent}: {:?}",
                batch.iter().map(|o| &o.profile).collect::<Vec<_>>()
            );
        }
    }
}

/// The host directory holds the lent login, so a probe there that finds no
/// login does say the login is gone.
#[test]
fn a_lent_login_missing_from_its_host_directory_is_recorded() {
    let now = super::fsx::now();
    let tmp = private_root();
    for p in ["a", "b"] {
        fs::create_dir(tmp.path().join(p)).unwrap();
    }
    let state = State::new(tmp.path()).unwrap();
    state.ensure().unwrap();
    lend(&state, "a", "b");
    let host_row = Observation {
        profile: "a".into(),
        account: "b".into(),
        report: UsageReport::empty(UsageState::NotLoggedIn),
    };
    record_usage_at(tmp.path(), &[host_row], now).unwrap();
    assert_eq!(
        state.try_load_probe_failed().unwrap().accounts,
        BTreeMap::from([("b".to_string(), now)])
    );
}

/// A damaged record is rewritten by the next recording, so it does not
/// stay damaged while every probe reads its login; the readings are saved
/// either way.
#[test]
fn a_damaged_record_is_rewritten_by_the_next_recording() {
    let now = super::fsx::now();
    let tmp = private_root();
    fs::create_dir(tmp.path().join("work")).unwrap();
    let state = State::new(tmp.path()).unwrap();
    state.ensure().unwrap();
    let path = state.dir.join(super::state::PROBE_FAILED);
    fs::write(&path, "{not json").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    assert!(state.try_load_probe_failed().is_err());
    assert!(state.load_probe_failed().is_empty());

    record_usage_at(tmp.path(), &[observe("work", read_ok(5.0, 20.0, now))], now).unwrap();
    assert!(state.try_load_probe_failed().unwrap().accounts.is_empty());
    assert!(
        state
            .try_load_usage()
            .unwrap()
            .accounts
            .contains_key("work")
    );
}

/// A failure to save the record does not lose the batch's readings.
#[test]
fn a_record_that_cannot_be_saved_keeps_the_readings() {
    let now = super::fsx::now();
    let tmp = private_root();
    for p in ["work", "gone"] {
        fs::create_dir(tmp.path().join(p)).unwrap();
    }
    let state = State::new(tmp.path()).unwrap();
    state.ensure().unwrap();
    // A directory in the record's place: the atomic rename onto it fails.
    let path = state.dir.join(super::state::PROBE_FAILED);
    fs::create_dir(&path).unwrap();
    fs::write(path.join("keep"), "x").unwrap();
    let batch = [
        observe("work", read_ok(5.0, 20.0, now)),
        observe("gone", UsageReport::empty(UsageState::NotLoggedIn)),
    ];
    assert!(record_usage_at(tmp.path(), &batch, now).is_err());
    assert!(
        state
            .try_load_usage()
            .unwrap()
            .accounts
            .contains_key("work")
    );
}

/// `profile login` and a status-line reading end a failed-probe mark: each
/// shows the login works, and `profile usage` serves a fresh status-line
/// reading without probing, so no probe would end it.
#[test]
fn a_sign_in_ends_the_mark() {
    let tmp = private_root();
    fs::create_dir(tmp.path().join("work")).unwrap();
    let state = State::new(tmp.path()).unwrap();
    state.ensure().unwrap();
    let marked = super::state::ProbeFailedFile {
        accounts: BTreeMap::from([("work".to_string(), 1), ("other".to_string(), 1)]),
        ..Default::default()
    };
    state.save_probe_failed(&marked).unwrap();

    let store = crate::commands::profile::store::ProfileStore::new(tmp.path().to_path_buf());
    super::signed_in(&store, &n("work"));
    assert_eq!(
        state.try_load_probe_failed().unwrap().accounts,
        BTreeMap::from([("other".to_string(), 1)])
    );
    // The status line's recorder calls the same removal.
    state.clear_probe_failed("other").unwrap();
    assert!(!state.dir.join(super::state::PROBE_FAILED).exists());
    // With no record, nothing is written.
    super::signed_in(&store, &n("work"));
    assert!(!state.dir.join(super::state::PROBE_FAILED).exists());
}

/// An old reading at or above the overflow gate's session threshold (85)
/// but under the auto-switch threshold (90) still shows no gate capacity:
/// use only rises until a reset. With a gate it is kept, so the login is
/// never counted as gate capacity on the strength of having no reading.
/// Under the gate's threshold, or with no gate, it counts as none.
#[test]
fn a_stale_reading_without_gate_capacity_is_kept() {
    use crate::commands::profile::overflow::Gate;
    let gate = Gate {
        wait: 1800,
        unknown_reset: false,
        session_at: 85,
        week_at: 90,
    };
    let profiles = vec![n("work"), n("spare")];
    let kept = |pct: f64, gate: Option<&Gate>| {
        let readings = BTreeMap::from([("spare".to_string(), reading(pct, 10.0, 2 * HOUR, NOW))]);
        let all = Pool {
            profiles: &profiles,
            readings: &readings,
            threshold: 90,
            exclude: &[],
            now: NOW,
        };
        let targets = Targets::of(&all, "work", &BTreeMap::new(), MAX_AGE, gate);
        let kept = targets.pool(&all).readings.contains_key("spare");
        assert_eq!(
            kept,
            candidate::ranked_on(&readings["spare"], 90, gate, MAX_AGE, NOW)
        );
        kept
    };
    assert!(kept(87.0, Some(&gate)));
    assert!(!kept(87.0, None));
    assert!(!kept(40.0, Some(&gate)));
    // At the auto-switch threshold it is kept with or without a gate.
    assert!(kept(95.0, None));
}
