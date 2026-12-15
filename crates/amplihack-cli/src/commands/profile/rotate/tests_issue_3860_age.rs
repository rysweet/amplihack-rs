//! Issue #3860, review round 8, finding 2, as ruled by the maintainer: a
//! reader that decides on a reading's age uses the point's `observed_at`
//! when it has one, not the time of the line that holds it.
//!
//! Since round 7 a cycle writes the reading a watch kept for a login above
//! the ceiling into its own line, with the time the reading was taken
//! (`history::kept_points`). The newest line can so hold a reading far older
//! than the line. The last good stand-in for a failed probe (`last_good`,
//! rule L1) must judge that reading by its own time.
//!
//! The cycle runs on the #2910 fixture, as in `tests_issue_3755_room.rs`:
//! `work` is a plan login at 100% of its session and `lg`'s probe read
//! nothing. The tests assert the stand-in, the outcome and the live login.
//! None reads wording.

use super::last_good;
use crate::commands::profile::rotate::cycle::CycleOutcome;
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::{
    Fleet, clock, fleet, reporter, run, unread,
};
use crate::commands::profile::rotate::measure::ProbeLabel;
use crate::commands::profile::rotate::tests_issue_1804_cycle::n;
use crate::commands::profile::rotate::tests_issue_1870::exh;
use crate::commands::profile::usage_history::{self, Entry, Point, Writer};
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;

/// Six hours: older than one session window, the stand-in's age limit.
const OLD: i64 = 6 * 3600;
/// The newest line is a minute old.
const LINE_AGE: i64 = 60;

/// One line, a minute before the decision clock, holding `who`'s reading
/// taken `taken` seconds before the clock: session 10%, week 40%, with the
/// week resetting in three days.
fn newest_line_with(f: &Fleet, who: &str, taken: i64) {
    let dir = f.e.root.join(".auto-switch.d");
    fs::create_dir_all(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    let point = Point {
        s: Some(10),
        w: 40,
        w_reset: Some(clock() + 3 * 86_400),
        s_reset: None,
        observed_at: Some(clock() - taken),
        no_session_limit: false,
        passive: false,
    };
    let entry = Entry {
        at: clock() - LINE_AGE,
        profiles: BTreeMap::from([(who.to_string(), point)]),
        by: Some(Writer::Rotate),
        unknown: Vec::new(),
        spent: BTreeMap::new(),
    };
    usage_history::append_with(&f.e.root, &entry, clock(), None).unwrap();
}

/// A cycle off the full `work` with `lg`'s probe failed.
fn cycle(f: &Fleet) -> CycleOutcome {
    f.model_week("lg", 10.0);
    run(
        f,
        reporter(),
        exh(100.0, 75.0),
        &[("lg", unread())],
        &[("lg", ProbeLabel::Http429)],
    )
}

#[test]
fn a_kept_reading_older_than_five_hours_in_the_newest_line_is_no_last_good_reading() {
    let f = fleet(&["lg"], &[]);
    newest_line_with(&f, "lg", OLD);
    let got = last_good(&f.e.root, &[n("lg")], clock());
    assert!(got.is_empty(), "{got:?}");
}

#[test]
fn a_recent_reading_in_the_newest_line_is_dated_by_when_it_was_taken() {
    let f = fleet(&["lg"], &[]);
    newest_line_with(&f, "lg", 1800);
    let got = last_good(&f.e.root, &[n("lg")], clock());
    assert_eq!(got.get(&n("lg")).map(|lg| lg.at), Some(clock() - 1800));
}

#[test]
fn a_kept_reading_older_than_five_hours_does_not_stand_in_for_a_failed_probe() {
    let f = fleet(&["lg"], &[]);
    newest_line_with(&f, "lg", OLD);
    let out = cycle(&f);
    assert_ne!(out, CycleOutcome::Swapped, "{}", f.log());
    assert!(f.live_is("work"), "{}", f.log());
}

/// The companion: the same line with a reading half an hour old stands in,
/// and the cycle moves onto it, so the test above fails for the age alone.
#[test]
fn a_recent_reading_in_the_newest_line_stands_in_for_a_failed_probe() {
    let f = fleet(&["lg"], &[]);
    newest_line_with(&f, "lg", 1800);
    let out = cycle(&f);
    assert_eq!(out, CycleOutcome::Swapped, "{}", f.log());
    assert!(f.live_is("lg"), "{}", f.log());
}
