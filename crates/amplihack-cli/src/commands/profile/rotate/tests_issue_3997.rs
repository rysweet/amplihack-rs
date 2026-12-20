//! Issue #3997: the rotator keeps no stored marks on a login. A limit a step
//! met is a one-time event, handed to the next cycle in a file of its own,
//! counted for that cycle only and removed; every later cycle decides from
//! its own readings.
//!
//! The cycle tests run the real `run_cycle` on the fleet of
//! `tests_issue_2910_fixture`: the real swap, ledger and log under a
//! temporary HOME and profile root, with stand-in readings and a synthetic
//! clock. `work` is live. The ledger tests load and save the real ledger.
//! They assert on the saved ledger's keys, the hand-off folder and which
//! login is live, and pin no wording.

use super::daemon::wake::handed_on;
use super::decide::target_seen::tests_issue_2910_fixture::{
    Fleet, clock, fleet, name, reporter, run,
};
use super::decide::{Probed, Reading, Win, Windows};
use super::ledger::RotateState;
use super::log::Sink;
use super::spend_blocks::{KEY_EXHAUSTED, KEY_RATE_LIMITED, SPEND_LIMIT};
use super::step_block::{handoff, note_key_limit, note_limit};
use crate::commands::profile::rotate::cycle::CycleOutcome;
use crate::commands::recipe::run::limit_patterns::LimitKind;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::PermissionsExt;

const DAY: i64 = 86_400;
/// The keys older binaries stored their marks under.
const OLD_KEYS: [&str; 2] = ["overflow_blocked", "platform_block"];

/// A reading of `session`% and `week`%, both resetting a day from now; a
/// window at 100% reads exhausted, as a probe gives it.
fn probe(session: f64, week: f64) -> Probed {
    let reset = Some(clock() + DAY);
    let reading = if session >= 100.0 || week >= 100.0 {
        Reading::Exhausted {
            session: Some(session),
            week: Some(week),
        }
    } else {
        Reading::Measured { session, week }
    };
    Probed {
        reading,
        windows: Windows {
            session: Some(Win {
                used: session,
                resets_at: reset,
            }),
            week: Some(Win {
                used: week,
                resets_at: reset,
            }),
            ..Windows::default()
        },
        ..Probed::platform()
    }
}

/// The saved ledger as JSON.
fn raw(rs: &RotateState) -> Value {
    serde_json::from_slice(&fs::read(&rs.ledger).unwrap()).unwrap()
}

/// Whether the saved ledger holds any key an older binary stored a mark in.
fn holds_a_mark(rs: &RotateState) -> bool {
    let l = raw(rs);
    OLD_KEYS.iter().any(|k| l.get(k).is_some())
}

/// Adds `marks` to the saved ledger as an older binary wrote them: each
/// key of `marks` at the top level, the file still private.
fn old_ledger(rs: &RotateState, marks: Value) {
    let mut l = raw(rs);
    for (k, v) in marks.as_object().unwrap() {
        l[k] = v.clone();
    }
    fs::write(&rs.ledger, serde_json::to_vec_pretty(&l).unwrap()).unwrap();
    let mode = fs::metadata(&rs.ledger).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
}

/// A mark an older binary stored on a login, standing for a day more. It
/// names no limit kind, so no reading ended it in the binary that wrote it.
fn old_mark() -> Value {
    let t = clock();
    json!({"at": t - 60, "until": t + DAY, "reason": "spend_limit"})
}

/// Loads and saves the ledger, as any cycle does.
fn load_and_save(rs: &RotateState) {
    let l = rs.load_ledger().expect("the ledger loads").unwrap();
    rs.save_ledger(&l).unwrap();
}

// --- (a) An old ledger loads, and its next save holds no mark ----------------

#[test]
fn an_old_ledger_with_marks_loads_and_its_next_save_holds_none() {
    let f = fleet(&[], &[]);
    let t = clock();
    old_ledger(
        &f.e.rs,
        json!({
            "overflow_blocked": {"spare": old_mark()},
            "platform_block": {"at": t - 60, "until": t + DAY, "reason": "key_exhausted"},
        }),
    );
    assert!(holds_a_mark(&f.e.rs));
    load_and_save(&f.e.rs);
    assert!(!holds_a_mark(&f.e.rs), "{}", raw(&f.e.rs));
}

#[test]
fn an_old_ledger_with_malformed_or_oversized_marks_loads_and_its_next_save_holds_none() {
    let oversized: serde_json::Map<String, Value> = (0..300)
        .map(|i| (format!("login-{i:03}"), old_mark()))
        .collect();
    let cases = [
        json!({"overflow_blocked": {"not a name!": {"until": "soon"}, "x": 5}}),
        json!({"overflow_blocked": [1, 2], "platform_block": "garbage"}),
        json!({"platform_block": {"at": 1, "until": 0, "reason": "no such reason"}}),
        json!({"overflow_blocked": Value::Object(oversized)}),
    ];
    for marks in cases {
        let f = fleet(&[], &[]);
        old_ledger(&f.e.rs, marks.clone());
        load_and_save(&f.e.rs);
        assert!(!holds_a_mark(&f.e.rs), "{marks}: {}", raw(&f.e.rs));
    }
}

// --- (b) An old mark keeps no login with room out ------------------------------

#[test]
fn a_login_with_an_old_mark_and_a_reading_with_room_is_the_target() {
    let f = fleet(&[], &[]);
    old_ledger(&f.e.rs, json!({"overflow_blocked": {"spare": old_mark()}}));
    let table = [("spare", probe(10.0, 20.0))];
    let out = run(&f, reporter(), probe(100.0, 40.0), &table, &[]);
    let log = f.log();
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("spare"), "{log}");
    assert!(!holds_a_mark(&f.e.rs), "{}", raw(&f.e.rs));
}

// --- (c) A full reading passes a login over, and nothing is stored -----------

#[test]
fn a_login_reading_session_or_week_at_100_is_passed_over_and_no_mark_is_saved() {
    for (session, week) in [(100.0, 30.0), (30.0, 100.0)] {
        let f = fleet(&["other"], &[]);
        // An older binary's mark on the full login is dropped by the save.
        old_ledger(&f.e.rs, json!({"overflow_blocked": {"spare": old_mark()}}));
        let table = [
            ("spare", probe(session, week)),
            ("other", probe(10.0, 20.0)),
        ];
        let out = run(&f, reporter(), probe(100.0, 40.0), &table, &[]);
        let log = f.log();
        assert_eq!(out, CycleOutcome::Swapped, "{session}/{week}: {log}");
        assert!(f.live_is("other"), "{session}/{week}: {log}");
        assert!(!holds_a_mark(&f.e.rs), "{}", raw(&f.e.rs));
    }
}

// --- (d) A step's limit is one event, for one cycle ----------------------------

/// The hand-offs waiting under `f`.
fn waiting(f: &Fleet) -> BTreeSet<String> {
    handoff::pending(&f.e.rs)
}

/// A session limit a step met on `who`, through the step's own writer.
fn step_limit(f: &Fleet, who: &str) {
    let (at, reset) = (clock() - 60, Some(clock() + DAY));
    note_limit(&f.e.root, &name(who), at, reset, LimitKind::Session);
}

#[test]
fn a_step_limit_on_the_live_login_is_handed_on_and_the_cycle_that_reads_it_leaves() {
    let f = fleet(&[], &[]);
    let before = fs::read(&f.e.rs.ledger).unwrap();
    step_limit(&f, "work");
    // One hand-off, which wakes a waiting rotator; the ledger is untouched.
    assert_eq!(waiting(&f).len(), 1);
    assert!(handed_on(&BTreeSet::new(), &f.e.rs));
    assert_eq!(fs::read(&f.e.rs.ledger).unwrap(), before);

    // The cycle that reads it leaves `work`, though its reading has room.
    let table = [("spare", probe(10.0, 20.0))];
    let out = run(&f, reporter(), probe(30.0, 40.0), &table, &[]);
    let log = f.log();
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("spare"), "{log}");
    assert!(waiting(&f).is_empty(), "the hand-off is removed: {log}");
    assert!(!handed_on(&BTreeSet::new(), &f.e.rs));
    assert!(!holds_a_mark(&f.e.rs), "{}", raw(&f.e.rs));
}

#[test]
fn a_step_limit_counts_for_one_cycle_and_the_next_decides_from_the_reading() {
    let f = fleet(&["other"], &[]);
    step_limit(&f, "other");
    let table = [("spare", probe(100.0, 40.0)), ("other", probe(10.0, 20.0))];
    // The cycle that reads the event passes `other` over, though it reads
    // with room, and removes the hand-off.
    let out = run(&f, reporter(), probe(100.0, 40.0), &table, &[]);
    let log = f.log();
    assert_ne!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("work"), "{log}");
    assert!(waiting(&f).is_empty(), "the hand-off is removed: {log}");
    assert!(!holds_a_mark(&f.e.rs), "{}", raw(&f.e.rs));
    // The next cycle has no event and moves onto `other` on its reading.
    let out = run(&f, reporter(), probe(100.0, 40.0), &table, &[]);
    let log = f.log();
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("other"), "{log}");
}

#[test]
fn an_older_binarys_hand_off_with_until_is_read_as_one_event() {
    let f = fleet(&[], &[]);
    let rs = &f.e.rs;
    handoff::ensure(rs).unwrap();
    let t = clock();
    let body =
        json!({"version": 1, "login": "spare", "at": t - 60, "until": t + DAY, "kind": "spend"});
    let path = handoff::dir(rs).join(format!("spare.{t}.1.json"));
    fs::write(&path, body.to_string()).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    let mut out = Sink::new(None, false, true);
    let events = handoff::apply_pending(rs, t, &mut out);
    assert_eq!(events.get(&name("spare")), Some(&SPEND_LIMIT));
    assert_eq!(events.len(), 1);
    assert!(handoff::pending(rs).is_empty(), "read once and removed");
}

#[test]
fn a_hand_off_read_by_a_cycle_that_stops_before_deciding_is_kept() {
    // The prelude reads the event, then stops (hand-fix guidance, a live
    // login it cannot use, an error): the file stays for the next cycle.
    let f = fleet(&[], &[]);
    let rs = &f.e.rs;
    note_limit(&f.e.root, &name("spare"), clock(), None, LimitKind::Session);
    assert_eq!(waiting(&f).len(), 1);
    let mut out = Sink::new(None, false, true);
    let read = handoff::read_pending(rs, clock(), &mut out);
    assert!(!read.is_empty());
    assert_eq!(waiting(&f).len(), 1, "reading alone removes nothing");
    read.keep(clock(), &mut out);
    assert_eq!(waiting(&f).len(), 1, "kept for the next cycle");

    // The next cycle that decides reads the same event and removes it.
    let events = handoff::read_pending(rs, clock(), &mut out).consume(rs, clock(), &mut out);
    assert_eq!(events.len(), 1);
    assert!(events.contains_key(&name("spare")));
    assert!(waiting(&f).is_empty(), "removed once the cycle decides");
}

// --- Case C: an API-key error is one event, never a stored mark --------------

/// Sets the saved ledger's live login to an API-key profile, as a cycle
/// that moved onto one records it.
fn live_on_the_key(rs: &RotateState) {
    let mut l = raw(rs);
    l["live_kind"] = json!("platform");
    fs::write(&rs.ledger, serde_json::to_vec_pretty(&l).unwrap()).unwrap();
}

#[test]
fn an_api_key_error_writes_one_hand_off_and_no_ledger_change() {
    let f = fleet(&[], &[]);
    let before = fs::read(&f.e.rs.ledger).unwrap();
    note_key_limit(
        &f.e.root,
        Some(&name("spare")),
        clock(),
        None,
        KEY_EXHAUSTED,
    );
    assert_eq!(waiting(&f).len(), 1);
    assert!(handed_on(&BTreeSet::new(), &f.e.rs));
    assert_eq!(
        fs::read(&f.e.rs.ledger).unwrap(),
        before,
        "the ledger is untouched"
    );
    let log = f.log();
    let lines: Vec<&str> = log.lines().filter(|l| l.contains("spare")).collect();
    assert_eq!(lines.len(), 1, "{log}");
    assert!(!log.to_lowercase().contains("block"), "{log}");

    // The cycle's prelude reads it as one event on the key and removes it.
    let mut out = Sink::new(None, false, true);
    let events = handoff::apply_pending(&f.e.rs, clock(), &mut out);
    assert_eq!(events.get(&name("spare")), Some(&KEY_EXHAUSTED));
    assert!(waiting(&f).is_empty());
    assert!(!holds_a_mark(&f.e.rs), "{}", raw(&f.e.rs));
}

#[test]
fn an_api_key_error_naming_no_profile_goes_to_the_live_api_key_profile_only() {
    // Live on the API key: the event names the live profile.
    let f = fleet(&[], &[]);
    live_on_the_key(&f.e.rs);
    note_key_limit(&f.e.root, None, clock(), None, KEY_RATE_LIMITED);
    let mut out = Sink::new(None, false, true);
    let events = handoff::apply_pending(&f.e.rs, clock(), &mut out);
    assert_eq!(events.get(&name("work")), Some(&KEY_RATE_LIMITED));
    assert_eq!(events.len(), 1);

    // Live on a plan login: no profile to name, so nothing is handed on.
    let f = fleet(&[], &[]);
    let before = fs::read(&f.e.rs.ledger).unwrap();
    note_key_limit(&f.e.root, None, clock(), None, KEY_EXHAUSTED);
    assert!(waiting(&f).is_empty());
    assert_eq!(fs::read(&f.e.rs.ledger).unwrap(), before);
    assert!(!f.log().to_lowercase().contains("block"), "{}", f.log());
}
