//! Issue #3765: `rotate status` counts a login as usable now only with the
//! session room a swap target needs, under the rotator's own `--session-at`
//! and `--margin`: below 95% and at or below 92% under 95/3. The line comes
//! from the running rotator's records (`--session-at` from `gate.json`,
//! `--margin` from `rotator.json`), else from the rotator's variables. `profile usage` keeps its own threshold with no margin.
//!
//! Each test writes a usage history into a scratch profile root under
//! `TMPDIR` (`tests_swap::env`) and reads the figures through
//! `history::capacity_figures_with`, given the rotator's state and an
//! environment closure, so the process environment plays no part. The
//! tests check counts, not wording.

use super::super::daemon::DaemonState;
use super::super::gate_record;
use super::super::self_record;
use super::super::settings::{self, Settings};
use super::super::tests_swap::{Env, env};
use super::{capacity_figures_with, load_with};
use crate::commands::profile::capacity_summary::{Line, usable_now};
use crate::commands::profile::rotate::TuneFlags;
use crate::commands::profile::usage_history::{self, Entry, Point, Writer};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt;

/// 2026-10-30T16:15:00Z.
const T: i64 = 1_793_376_900;
const PID: u32 = 4242;

/// A reading at `T` with the session at `s`% and the week at 40%.
fn pt(s: u8) -> Point {
    Point {
        s: Some(s),
        w: 40,
        w_reset: Some(T + 3 * 86_400),
        s_reset: None,
        observed_at: Some(T),
        no_session_limit: false,
        passive: false,
    }
}

/// One rotator entry: `login-a` at 94% of its session, `login-b` at 92%.
fn write_history(e: &Env) {
    let profiles = BTreeMap::from([
        ("login-a".to_string(), pt(94)),
        ("login-b".to_string(), pt(92)),
    ]);
    let entry = Entry {
        at: T,
        profiles,
        by: Some(Writer::Rotate),
        unknown: Vec::new(),
        spent: BTreeMap::new(),
    };
    let dir = e.root.join(".auto-switch.d");
    fs::create_dir_all(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    let file = dir.join(usage_history::FILE);
    fs::write(&file, format!("{}\n", usage_history::to_line(&entry))).unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
}

/// The rotator's settings with `--session-at at --margin margin`.
fn rotator(at: u8, margin: u8) -> Settings {
    let mut s = settings::resolve(&TuneFlags::default(), None, &|_| None).unwrap();
    s.session_at = at;
    s.margin = margin;
    s
}

/// Both records of the rotator `pid` running with `--session-at at
/// --margin margin`, as `rotate watch` writes them.
fn records(e: &Env, pid: u32, at: u8, margin: u8) {
    gate_record::write(&e.rs, pid, &rotator(at, margin)).unwrap();
    self_record::write(&e.rs, pid, margin, false).unwrap();
}

/// The records of an older rotator: a gate record and a rotator record with
/// no margin.
fn records_without_margin(e: &Env, at: u8) {
    gate_record::write(&e.rs, PID, &rotator(at, 3)).unwrap();
    let mut r = self_record::SelfRecord::new(PID, 3, false);
    r.margin = None;
    e.rs.write(self_record::FILE, &serde_json::to_vec(&r).unwrap())
        .unwrap();
}

/// An environment that gives only `vars`.
fn vars(vars: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<OsString> {
    move |k| {
        vars.iter()
            .find(|(name, _)| *name == k)
            .map(|(_, v)| OsString::from(v))
    }
}

fn usable(
    e: &Env,
    state: DaemonState,
    env: &dyn Fn(&str) -> Option<OsString>,
) -> serde_json::Value {
    capacity_figures_with(&e.root, T + 60, state, env)["usable"].clone()
}

#[test]
fn the_running_rotator_s_line_counts_only_a_login_with_session_room() {
    let e = env();
    write_history(&e);
    records(&e, PID, 95, 3);
    // The usage variable plays no part.
    let env = vars(&[("AMPLIHACK_PROFILE_USAGE_USABLE_SESSION_PCT", "100")]);
    assert_eq!(usable(&e, DaemonState::Running(PID), &env), 1);
}

#[test]
fn a_record_of_another_rotator_gives_way_to_the_variables() {
    let e = env();
    write_history(&e);
    records(&e, PID + 1, 100, 0);
    let env = vars(&[
        ("AMPLIHACK_ROTATE_SESSION_AT", "95"),
        ("AMPLIHACK_ROTATE_MARGIN", "3"),
    ]);
    assert_eq!(usable(&e, DaemonState::Running(PID), &env), 1);
    assert_eq!(usable(&e, DaemonState::Stopped, &env), 1);
    let env = vars(&[
        ("AMPLIHACK_ROTATE_SESSION_AT", "95"),
        ("AMPLIHACK_ROTATE_MARGIN", "0"),
    ]);
    assert_eq!(usable(&e, DaemonState::Stopped, &env), 2);
}

#[test]
fn a_record_without_a_margin_takes_the_margin_variable() {
    let e = env();
    write_history(&e);
    records_without_margin(&e, 95);
    let env = vars(&[("AMPLIHACK_ROTATE_MARGIN", "0")]);
    assert_eq!(usable(&e, DaemonState::Running(PID), &env), 2);
    let env = vars(&[]);
    // The default margin, 5: neither 94% nor 92% is at or below 90%.
    assert_eq!(usable(&e, DaemonState::Running(PID), &env), 0);
}

#[test]
fn an_invalid_variable_falls_back_to_its_default_with_a_warning() {
    let e = env();
    write_history(&e);
    let env = vars(&[
        ("AMPLIHACK_ROTATE_SESSION_AT", "95"),
        ("AMPLIHACK_ROTATE_MARGIN", "lots"),
    ]);
    let h = load_with(&e.root, T + 60, DaemonState::Stopped, &env).expect("a recorded cycle");
    assert_eq!(h.line, Line { at: 95, margin: 5 });
    assert_eq!(h.warnings.len(), 1, "{:?}", h.warnings);
}

#[test]
fn a_record_without_a_margin_warns_only_for_the_margin_variable() {
    let e = env();
    write_history(&e);
    records_without_margin(&e, 95);
    // The record gives the session line, so its variable cannot warn.
    let env = vars(&[
        ("AMPLIHACK_ROTATE_SESSION_AT", "lots"),
        ("AMPLIHACK_ROTATE_MARGIN", "3"),
    ]);
    let h = load_with(&e.root, T + 60, DaemonState::Running(PID), &env).expect("a recorded cycle");
    assert_eq!(h.line, Line { at: 95, margin: 3 });
    assert!(h.warnings.is_empty(), "{:?}", h.warnings);
    let env = vars(&[
        ("AMPLIHACK_ROTATE_SESSION_AT", "lots"),
        ("AMPLIHACK_ROTATE_MARGIN", "lots"),
    ]);
    let h = load_with(&e.root, T + 60, DaemonState::Running(PID), &env).expect("a recorded cycle");
    assert_eq!(h.line, Line { at: 95, margin: 5 });
    assert_eq!(h.warnings.len(), 1, "{:?}", h.warnings);
}

#[test]
fn a_refused_record_of_the_running_rotator_gives_way_to_the_variables_with_a_warning() {
    let e = env();
    write_history(&e);
    e.rs.write(gate_record::FILE, b"not a record").unwrap();
    let env = vars(&[
        ("AMPLIHACK_ROTATE_SESSION_AT", "95"),
        ("AMPLIHACK_ROTATE_MARGIN", "3"),
    ]);
    let h = load_with(&e.root, T + 60, DaemonState::Running(PID), &env).expect("a recorded cycle");
    assert_eq!(h.line, Line { at: 95, margin: 3 });
    assert_eq!(h.warnings.len(), 1, "{:?}", h.warnings);
    // A stopped rotator's record is not read, so it gives no warning.
    let h = load_with(&e.root, T + 60, DaemonState::Stopped, &env).expect("a recorded cycle");
    assert!(h.warnings.is_empty(), "{:?}", h.warnings);
}

#[test]
fn profile_usage_with_no_margin_still_counts_94_percent() {
    let p = pt(94);
    assert!(usable_now(&p, 95), "profile usage, margin 0");
    assert!(
        !usable_now(&p, Line { at: 95, margin: 3 }),
        "rotate status, 95/3"
    );
    assert!(usable_now(&pt(92), Line { at: 95, margin: 3 }));
}

/// Issue #3765: the margin is not in the gate record, which an older
/// auto-switch reads with `deny_unknown_fields`; the gate record keeps the
/// fields it had before this issue, so that reader still has a gate.
#[test]
fn the_gate_record_has_no_margin_field_for_older_readers() {
    let e = env();
    records(&e, PID, 95, 3);
    let raw = fs::read(e.rs.dir.join(gate_record::FILE)).unwrap();
    let v: serde_json::Value = serde_json::from_slice(&raw).unwrap();
    let keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(
        keys.iter()
            .copied()
            .collect::<std::collections::BTreeSet<_>>(),
        [
            "version",
            "pid",
            "overflow_wait",
            "overflow_unknown_reset",
            "session_at",
            "week_at"
        ]
        .into_iter()
        .collect(),
        "{keys:?}"
    );
    let raw = fs::read(e.rs.dir.join(self_record::FILE)).unwrap();
    let v: serde_json::Value = serde_json::from_slice(&raw).unwrap();
    assert_eq!(v["margin"], 3, "the margin is in rotator.json");
}

/// A rotator record with a margin above 100 gives way to the variable, with
/// a warning, and still honours the switch hold.
#[test]
fn an_out_of_range_margin_gives_way_to_the_variable_with_a_warning() {
    let e = env();
    write_history(&e);
    gate_record::write(&e.rs, PID, &rotator(95, 3)).unwrap();
    let mut r = self_record::SelfRecord::new(PID, 3, false);
    r.margin = Some(200);
    e.rs.write(self_record::FILE, &serde_json::to_vec(&r).unwrap())
        .unwrap();
    let env = vars(&[("AMPLIHACK_ROTATE_MARGIN", "0")]);
    let h = load_with(&e.root, T + 60, DaemonState::Running(PID), &env).expect("a recorded cycle");
    assert_eq!(h.line, Line { at: 95, margin: 0 });
    assert_eq!(h.warnings.len(), 1, "{:?}", h.warnings);
    assert!(self_record::honours_hold(&e.rs, PID));
}
