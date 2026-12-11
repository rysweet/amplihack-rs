//! Issue #3755, change 2: a plan login whose reading has a week below 100%
//! and no session window has room, for the target choice and for leaving
//! overflow, whether or not the reading carries the "no session limit" flag.
//! A login whose reading failed has no room. Wired from `last_good.rs`.
//!
//! The cycle runs on the #2910 fixture (`tests_issue_2910_fixture::fleet`):
//! the real swap, ledger and log under a private HOME and profile root, a
//! stand-in probe and a synthetic decision clock. `work` is live and marked
//! as an overflow login; `spare` is the only plan login. The stand-in
//! readings are a probe with no session window, and usage-history points
//! with no session figure. No login is read, no `claude` starts and no
//! request is made. The tests assert on the outcome, the live login and
//! the counts; they pin no wording.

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
fn a_probe_with_a_week_and_no_session_window_is_chosen_to_leave_overflow() {
    let f = fleet(&[], &[]);
    let out = leave_overflow(&f, week_only(40.0), &[]);
    assert_eq!(out, CycleOutcome::Swapped, "{}", f.log());
    assert!(!f.live_is("work"), "{}", f.log());
    assert!(f.log().contains("reason=overflow-out"), "{}", f.log());
}

#[test]
fn a_last_good_point_with_no_session_figure_is_chosen_off_a_full_plan_login() {
    // `work` is a plan login at 100% of its session; `spare`'s probe read
    // nothing and its last good point has a week and no session figure.
    // The swap is due and `lg`'s per-model week is known, so the gate
    // takes it on its last good reading (#2820, #3691). Before #3755 that
    // reading was refused and `lg` was no target at all.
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
    assert_eq!(out, CycleOutcome::Swapped, "{}", f.log());
    assert!(f.live_is("lg"), "{}", f.log());
}

#[test]
fn on_overflow_a_no_session_stand_in_is_judged_as_one_with_a_session_of_zero() {
    // A stand-in alone does not leave overflow (the leave needs a measured
    // plan login); a point with no session figure gets the same outcome as
    // one with a session of 0%, and the cycle line shows it as 0%.
    let outcome = |no_session: bool| {
        let f = fleet(&[], &[]);
        if no_session {
            history_no_session(&f, "spare", 600, 40);
        } else {
            f.history("spare", 600, 0, 40);
        }
        let out = leave_overflow(&f, unread(), &[("spare", ProbeLabel::Http429)]);
        assert!(f.log().contains("last s=0%,w=40%"), "{}", f.log());
        out
    };
    assert_eq!(outcome(true), outcome(false));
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
