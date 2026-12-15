//! Issue #3867: `--credit-fallback` and `AMPLIHACK_ROTATE_CREDIT_FALLBACK`.
//! The flag, then the variable (empty counts as unset), then none; a value
//! that is no valid profile name is an error naming the flag or variable;
//! `Settings::to_args` passes the setting on only when it is set.

use super::super::TuneFlags;
use super::super::control::{Fallback, credit_fallback_line, credit_fallback_with};
use super::super::daemon::DaemonState;
use super::super::ledger::RotateState;
use super::super::self_record::{self, SelfRecord};
use super::super::settings::{CreditFallback, Settings, resolve, resolve_for};
use crate::commands::profile::ProfileError;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::store::ProfileStore;
use std::ffi::OsString;

const VAR: &str = "AMPLIHACK_ROTATE_CREDIT_FALLBACK";

fn env_of(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<OsString> {
    move |k| {
        pairs
            .iter()
            .find(|(n, _)| *n == k)
            .map(|(_, v)| OsString::from(v))
    }
}

fn flag(v: &str) -> TuneFlags {
    TuneFlags {
        credit_fallback: Some(v.into()),
        ..TuneFlags::default()
    }
}

fn named(s: &Settings) -> Option<&'static str> {
    s.credit_fallback.name()
}

fn err(r: Result<Settings, ProfileError>) -> String {
    match r {
        Err(e @ ProfileError::RotateConfig(_)) => e.to_string(),
        other => panic!("expected RotateConfig, got {other:?}"),
    }
}

#[test]
fn none_by_default() {
    let s = resolve(&TuneFlags::default(), None, &env_of(&[])).unwrap();
    assert_eq!(named(&s), None);
    assert!(!s.to_args(true).iter().any(|a| a == "--credit-fallback"));
}

#[test]
fn the_flag_beats_the_variable() {
    let env = env_of(&[(VAR, "from-var")]);
    let s = resolve(&TuneFlags::default(), None, &env).unwrap();
    assert_eq!(named(&s), Some("from-var"));
    let s = resolve(&flag("from-flag"), None, &env).unwrap();
    assert_eq!(named(&s), Some("from-flag"));
    assert!(
        s.credit_fallback
            .is(&ProfileName::parse("from-flag").unwrap())
    );
}

#[test]
fn an_empty_variable_counts_as_unset() {
    let s = resolve(&TuneFlags::default(), None, &env_of(&[(VAR, "")])).unwrap();
    assert_eq!(named(&s), None);
}

#[test]
fn a_value_that_is_no_profile_name_is_refused_with_its_source_named() {
    for bad in ["", "../up", "has space", "a/b"] {
        assert!(ProfileName::parse(bad).is_err(), "{bad:?} parses");
        assert!(err(resolve(&flag(bad), None, &env_of(&[]))).contains("--credit-fallback"));
    }
    let env = env_of(&[(VAR, "a/b")]);
    assert!(err(resolve(&TuneFlags::default(), None, &env)).contains(VAR));
}

#[test]
fn to_args_round_trips_the_setting() {
    let s = resolve(&flag("reserve"), None, &env_of(&[])).unwrap();
    let args = s.to_args(false);
    let i = args
        .iter()
        .position(|a| a == "--credit-fallback")
        .expect("--credit-fallback in to_args");
    let back = resolve(&flag(&args[i + 1]), None, &env_of(&[])).unwrap();
    assert_eq!(back, s);
}

// --- `rotate status` and `profile usage` (issue #3867) ----------------------

const PID: u32 = 4242;

fn root() -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    std::fs::set_permissions(
        t.path(),
        std::os::unix::fs::PermissionsExt::from_mode(0o700),
    )
    .unwrap();
    RotateState::new(t.path()).ensure().unwrap();
    t
}

fn record(dir: &std::path::Path, pid: u32, fallback: Option<&'static str>) {
    let s = Settings {
        credit_fallback: fallback.map(CreditFallback::of).unwrap_or_default(),
        ..resolve(&TuneFlags::default(), None, &env_of(&[])).unwrap()
    };
    self_record::write_with(&RotateState::new(dir), pid, &s, None).unwrap();
}

fn fallback_named(n: &str) -> Fallback {
    Fallback::Named(ProfileName::parse(n).unwrap())
}

#[test]
fn the_running_rotators_record_gives_the_fallback_before_the_variable() {
    let t = root();
    record(t.path(), PID, Some("from-record"));
    let r = self_record::load(&RotateState::new(t.path()))
        .unwrap()
        .unwrap();
    assert_eq!(r.credit_fallback.as_deref(), Some("from-record"));
    let env = env_of(&[(VAR, "from-var")]);
    let got = credit_fallback_with(t.path(), DaemonState::Running(PID), &env);
    assert_eq!(got, fallback_named("from-record"));
}

#[test]
fn with_no_rotator_running_the_variable_gives_it() {
    let t = root();
    let env = env_of(&[(VAR, "from-var")]);
    let got = credit_fallback_with(t.path(), DaemonState::Stopped, &env);
    assert_eq!(got, fallback_named("from-var"));
    let none = credit_fallback_with(t.path(), DaemonState::Stopped, &env_of(&[]));
    assert_eq!(none, Fallback::None);
    let bad = credit_fallback_with(t.path(), DaemonState::Stopped, &env_of(&[(VAR, "a/b")]));
    assert_eq!(bad, Fallback::None);
}

/// Review of #3873: a running rotator's record is final. One that records
/// no fallback has none, whatever the reader's shell exports.
#[test]
fn a_running_rotator_with_no_recorded_fallback_shows_none_whatever_the_variable() {
    let t = root();
    let env = env_of(&[(VAR, "from-var")]);
    record(t.path(), PID, None);
    let got = credit_fallback_with(t.path(), DaemonState::Running(PID), &env);
    assert_eq!(got, Fallback::None);
}

/// Review round 1 of #3873, finding 7: a running rotator whose record cannot
/// be read has a fallback that is unknown, not none.
#[test]
fn a_running_rotator_whose_record_cannot_be_read_shows_the_fallback_unknown() {
    let t = root();
    let env = env_of(&[(VAR, "from-var")]);
    // No record at all for the running process.
    let got = credit_fallback_with(t.path(), DaemonState::Running(PID), &env);
    assert_eq!(got, Fallback::Unknown);
    // A record for another process is not the running rotator's.
    record(t.path(), PID + 1, Some("from-record"));
    let got = credit_fallback_with(t.path(), DaemonState::Running(PID), &env);
    assert_eq!(got, Fallback::Unknown);
    // A record that does not parse.
    let rs = RotateState::new(t.path());
    rs.write(self_record::FILE, b"{").unwrap();
    let got = credit_fallback_with(t.path(), DaemonState::Running(PID), &env);
    assert_eq!(got, Fallback::Unknown);
    let shown = credit_fallback_line(&got, None);
    assert_ne!(shown, credit_fallback_line(&Fallback::None, None));
}

#[test]
fn an_older_record_without_the_field_still_loads() {
    let t = root();
    let old = SelfRecord::new(PID, 5, None);
    assert_eq!(old.credit_fallback, None);
    let bytes = serde_json::to_vec(&old).unwrap();
    assert!(!String::from_utf8_lossy(&bytes).contains("credit_fallback"));
    RotateState::new(t.path())
        .write(self_record::FILE, &bytes)
        .unwrap();
    assert!(self_record::load(&RotateState::new(t.path())).is_ok());
    // An older running rotator writes no field, so it has no fallback.
    let env = env_of(&[(VAR, "from-var")]);
    let got = credit_fallback_with(t.path(), DaemonState::Running(PID), &env);
    assert_eq!(got, Fallback::None);
}

#[test]
fn the_status_field_names_the_fallback_and_whether_it_is_live() {
    let name = fallback_named("reserve");
    let off = credit_fallback_line(&name, Some("work"));
    let on = credit_fallback_line(&name, Some("reserve"));
    assert!(off.contains("reserve") && on.contains("reserve"));
    assert_ne!(off, on, "the field shows when the fallback is live");
    assert_eq!(credit_fallback_line(&Fallback::None, Some("work")), "-");
}

/// Review round 1 of #3873, finding 4: a rotator or one-shot cycle does not
/// start when the fallback names no profile in the store.
#[test]
fn a_fallback_that_is_not_a_profile_in_the_store_stops_the_start() {
    let t = tempfile::tempdir().unwrap();
    let store = ProfileStore::new(t.path().to_path_buf());
    store.add(&ProfileName::parse("reserve").unwrap()).unwrap();
    let tune = flag("missing");
    let err = resolve_for(&store, &tune, None, &env_of(&[])).unwrap_err();
    assert!(matches!(err, ProfileError::RotateConfig(_)), "{err:?}");
    let s = resolve_for(&store, &flag("reserve"), None, &env_of(&[])).unwrap();
    assert_eq!(s.credit_fallback.name(), Some("reserve"));
    let none = resolve_for(&store, &TuneFlags::default(), None, &env_of(&[])).unwrap();
    assert_eq!(none.credit_fallback.name(), None);
}

/// Review round 2 of #3873, ruling 12: the start check's error names where
/// the name came from, the flag or the variable.
#[test]
fn the_start_check_names_the_source_of_a_name_that_is_no_profile() {
    let t = tempfile::tempdir().unwrap();
    let store = ProfileStore::new(t.path().to_path_buf());
    let by_var = err(resolve_for(
        &store,
        &TuneFlags::default(),
        None,
        &env_of(&[(VAR, "missing")]),
    ));
    assert!(
        by_var.contains(VAR) && !by_var.contains("--credit-fallback"),
        "{by_var}"
    );
    let by_flag = err(resolve_for(&store, &flag("missing"), None, &env_of(&[])));
    assert!(
        by_flag.contains("--credit-fallback") && !by_flag.contains(VAR),
        "{by_flag}"
    );
}
