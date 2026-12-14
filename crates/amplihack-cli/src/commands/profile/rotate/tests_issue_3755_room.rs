//! Issue #3755, change 2: a plan login whose reading has a week below 100%
//! and no session window has room, whether or not the reading carries the
//! "no session limit" flag. The change is in two places: the capacity
//! summary's `usable_now`, and the rotator's last good stand-in
//! (`last_good.rs`, rules L4 and L6), which feeds the target choice off a
//! login that cannot run. A login whose reading failed has no room.
//!
//! What change 2 does not alter: the decision to leave overflow. A direct
//! or stored reading with a week and no session window was already read as
//! a session of 0% before #3755 (`Reading::from_report`, and
//! `usage_passive::fresh` through it), and `session_room::has_room` decides
//! on that reading; a last good stand-in alone never leaves overflow. The
//! two overflow tests below are therefore characterisations of behaviour
//! that held before this change, kept so that it is not lost. They are
//! named and described as such and would pass on the base.
//!
//! The cycle runs on the #2910 fixture (`tests_issue_2910_fixture::fleet`):
//! the real swap, ledger and log under a private HOME and profile root, a
//! stand-in probe and a synthetic decision clock. `work` is live and marked
//! as an overflow login; `spare` is the only plan login. The stand-in
//! readings are a probe with no session window, and usage-history points
//! with no session figure. No login is read, no `claude` starts and no
//! request is made. The tests assert on the outcome, the live login, the
//! readings and the counts; they pin no wording.

use crate::commands::profile::capacity_summary::usable_now;
use crate::commands::profile::rotate::cycle::CycleOutcome;
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::{
    Fleet, clock, expired, fleet, reporter, run, unread,
};
use crate::commands::profile::rotate::decide::{Probed, Reading};
use crate::commands::profile::rotate::measure::ProbeLabel;
use crate::commands::profile::rotate::tests_issue_1870::{exh, rd};
use crate::commands::profile::usage_history::{self, Entry, Point, Writer};
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;

/// A point with no session figure, `w` percent of the week used, the week
/// resetting in three days, and no "no session limit" flag.
fn no_session_point(w: u8, observed_at: i64) -> Point {
    Point {
        s: None,
        w,
        w_reset: Some(clock() + 3 * 86_400),
        s_reset: None,
        observed_at: Some(observed_at),
        no_session_limit: false,
        passive: false,
    }
}

/// `who`'s usage-history point with no session figure, `age` seconds before
/// the decision clock.
fn history_no_session(f: &Fleet, who: &str, age: i64, w: u8) {
    let dir = f.e.root.join(".auto-switch.d");
    fs::create_dir_all(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    let entry = Entry {
        at: clock() - age,
        profiles: BTreeMap::from([(who.to_string(), no_session_point(w, clock() - age))]),
        by: Some(Writer::Rotate),
        unknown: Vec::new(),
        spent: BTreeMap::new(),
    };
    usage_history::append_with(&f.e.root, &entry, clock(), None).unwrap();
}

/// A direct probe of a plan login that showed a week and no session window,
/// without the "no session limit" flag.
fn week_only(week: f64) -> Probed {
    let mut p = rd(0.0, week, None);
    p.windows.session = None;
    p.windows.no_session_limit = false;
    p
}

/// `work`, the live overflow login, healthy; `spare` with `probe`.
fn leave_overflow(f: &Fleet, probe: Probed, labels: &[(&str, ProbeLabel)]) -> CycleOutcome {
    f.mark_overflow("work");
    run(
        f,
        reporter(),
        rd(10.0, 10.0, None),
        &[("spare", probe)],
        labels,
    )
}

#[test]
fn a_week_below_100_with_no_session_window_counts_in_usable_now() {
    for flag in [false, true] {
        let p = Point {
            no_session_limit: flag,
            ..no_session_point(40, 0)
        };
        assert!(usable_now(&p, 95), "flag {flag}");
        let full = Point { w: 100, ..p };
        assert!(
            !usable_now(&full, 95),
            "a full week is not room, flag {flag}"
        );
    }
    let session = Point {
        s: Some(95),
        ..no_session_point(40, 0)
    };
    assert!(!usable_now(&session, 95), "a session figure keeps its rule");
}

#[test]
fn characterisation_a_probe_with_a_week_and_no_session_window_already_leaves_overflow() {
    // Behaviour that held before #3755, not a change it makes: a direct
    // probe with a week and no session window is read as a session of 0%
    // (`Reading::from_report`), and `has_room` takes that reading, so the
    // cycle leaves overflow for it.
    let probe = week_only(40.0);
    assert_eq!(
        probe.reading,
        Reading::Measured {
            session: 0.0,
            week: 40.0
        }
    );
    let f = fleet(&[], &[]);
    let out = leave_overflow(&f, probe, &[]);
    assert_eq!(out, CycleOutcome::Swapped, "{}", f.log());
    assert!(!f.live_is("work"), "{}", f.log());
}

#[test]
fn a_last_good_point_with_no_session_figure_is_ranked_but_not_swapped_on() {
    // `work` is a plan login at 100% of its session; `spare`'s probe read
    // nothing and its last good point has a week and no session figure.
    // The decision ranks `lg` on that point (#3755), but its read in the
    // cycle answered 429, so the gate rejects it (#3848, which withdraws the
    // #2820 and #3691 move on a last good reading) and the rotator stays.
    let f = fleet(&["lg"], &[]);
    history_no_session(&f, "lg", 1800, 40);
    f.model_week("lg", 10.0);
    let out = run(
        &f,
        reporter(),
        exh(100.0, 75.0),
        &[("lg", unread())],
        &[("lg", ProbeLabel::Http429)],
    );
    assert_ne!(out, CycleOutcome::Swapped, "{}", f.log());
    assert!(f.live_is("work"), "{}", f.log());
}

#[test]
fn characterisation_a_stand_in_alone_never_leaves_overflow() {
    // Behaviour that held before #3755 and still holds: the overflow leave
    // needs a measured plan login, so a last good stand-in, with a session
    // figure or without one, keeps the live overflow login. Change 2 alters
    // the stand-in's reading (see the next test), not this outcome.
    for no_session in [true, false] {
        let f = fleet(&[], &[]);
        if no_session {
            history_no_session(&f, "spare", 600, 40);
        } else {
            f.history("spare", 600, 0, 40);
        }
        let out = leave_overflow(&f, unread(), &[("spare", ProbeLabel::Http429)]);
        assert_ne!(out, CycleOutcome::Swapped, "{no_session}: {}", f.log());
        assert!(f.live_is("work"), "{no_session}: {}", f.log());
    }
}

#[test]
fn the_last_good_stand_in_reads_the_missing_session_as_zero() {
    use super::last_good as lg;
    let f = fleet(&[], &[]);
    history_no_session(&f, "spare", 600, 40);
    let spare = crate::commands::profile::rotate::tests_issue_1804_cycle::n("spare");
    let got = lg(&f.e.root, std::slice::from_ref(&spare), clock());
    assert_eq!(
        got[&spare].reading,
        Reading::Measured {
            session: 0.0,
            week: 40.0
        }
    );
}

#[test]
fn a_failed_reading_is_not_room_and_overflow_is_not_left_for_it() {
    // An unknown probe with no history, and a failed probe beside a
    // no-session point: neither is a target.
    let f = fleet(&[], &[]);
    let out = leave_overflow(&f, unread(), &[("spare", ProbeLabel::Http429)]);
    assert_ne!(out, CycleOutcome::Swapped, "{}", f.log());
    assert!(f.live_is("work"), "{}", f.log());

    let f = fleet(&[], &[]);
    history_no_session(&f, "spare", 600, 40);
    let out = leave_overflow(&f, expired(), &[]);
    assert_ne!(out, CycleOutcome::Swapped, "{}", f.log());
    assert!(f.live_is("work"), "{}", f.log());
}

#[test]
fn a_failed_reading_is_not_chosen_off_a_full_plan_login() {
    // As the stand-in case above, with no last good point: the failed
    // reading alone is not room.
    let f = fleet(&["lg"], &[]);
    f.model_week("lg", 10.0);
    let out = run(
        &f,
        reporter(),
        exh(100.0, 75.0),
        &[("lg", unread())],
        &[("lg", ProbeLabel::Http429)],
    );
    assert_ne!(out, CycleOutcome::Swapped, "{}", f.log());
    assert!(f.live_is("work"), "{}", f.log());
}
