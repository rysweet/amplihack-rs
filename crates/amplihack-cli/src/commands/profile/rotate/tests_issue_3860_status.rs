//! Issue #3860, review round 7 finding 3 at 64fd5bafa (PR #3864), as ruled
//! by the maintainer: `rotate status` counts a plan login above
//! `--target-week-max` from the cycle's own history line, not from an older
//! one.
//!
//! A watch keeps the reading of such a login until one of its windows resets
//! or a later read answers (`spent_read.rs`, issue #4031), and its week below
//! 100% is not marked spent: it may be weekly room above the ceiling. Each watch cycle that keeps its reading
//! records that reading in its own line, at the time it was taken, so the
//! newest line counts the login and the runway comes from the counted
//! figures.
//!
//! The fixture is `tests_issue_3716_cycle.rs`, as in
//! `tests_issue_3717_cycle.rs`: the real `run_cycle` of a watch on a private
//! HOME, a stand-in reader and a synthetic clock. The test asserts the
//! history lines and the status figures. None reads wording.

use super::tests::{DAY, STEP, cycle, private_run, reads, set, watch, week_at};
use crate::commands::profile::rotate::decide::Probed;
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::{
    clock, fleet, reporter,
};
use crate::commands::profile::rotate::history::capacity_figures;
use crate::commands::profile::usage_cmd::utc_time;
use crate::commands::profile::usage_history;

#[test]
fn a_login_above_the_ceiling_is_counted_from_the_cycles_own_line() {
    let f = fleet(&["alder"], &[]);
    private_run(&f, |t0| {
        let reset = t0 + 3 * DAY;
        // `alder` reads its week at 97%, above the 95 ceiling and below 100%.
        set("alder", week_at(97.0, reset));
        let mut c = watch(&f, reporter());
        let times = [t0, t0 + STEP, t0 + 2 * STEP, t0 + 7 * STEP];
        for t in times {
            cycle(&mut c, t, false);
            // Issue #4031: each later cycle reads it once more, in vain.
            set("alder", Probed::failed());
        }
        assert_eq!(reads("alder"), times.len());
        let (entries, warning) = usage_history::read_all(&f.e.root, clock());
        assert_eq!(warning, None);
        assert_eq!(entries.len(), times.len(), "one line a cycle");
        // Every line holds its reading, the last one 420 s after it was
        // taken, with the time it was taken; none marks it spent or unknown.
        for e in &entries {
            let point = e.profiles.get("alder");
            assert_eq!(point.map(|p| p.w), Some(97), "at {}", e.at);
            assert_eq!(point.and_then(|p| p.observed_at), Some(t0), "at {}", e.at);
            assert!(e.spent.is_empty(), "no spent mark at {}", e.at);
            assert!(!e.unknown.iter().any(|n| n == "alder"), "at {}", e.at);
        }
        let figures = capacity_figures(&f.e.root, t0 + 7 * STEP + 60);
        assert_eq!(figures["older"], 0, "{figures}");
        assert_eq!(figures["runway_from"], "counted", "{figures}");
    });
}

/// Review round 8, finding 2, as ruled by the maintainer: the capacity line
/// gives the age of the oldest reading in the newest line. The kept reading
/// of `alder`, taken at the first cycle, is that reading in the last line.
#[test]
fn the_capacity_line_dates_a_kept_reading_by_when_it_was_taken() {
    let f = fleet(&["alder"], &[]);
    private_run(&f, |t0| {
        let reset = t0 + 3 * DAY;
        set("alder", week_at(97.0, reset));
        let mut c = watch(&f, reporter());
        for t in [t0, t0 + STEP, t0 + 7 * STEP] {
            cycle(&mut c, t, false);
            set("alder", Probed::failed()); // Issue #4031: no later read answers.
        }
        let figures = capacity_figures(&f.e.root, t0 + 7 * STEP + 60);
        assert_eq!(figures["oldest"], utc_time(t0), "{figures}");
        assert_eq!(figures["older"], 0, "{figures}");
    });
}
