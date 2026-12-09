//! Issue #3717: a login a watch skips as spent (issue #3716) is recorded in
//! the usage history as spent, and `rotate status` counts it as a login with
//! no room whose rise while it was read stays in the rate. Wired from
//! `spent_read.rs`.
//!
//! The test runs the real `run_cycle` of a watch several times on one
//! context with the fixture of `tests_issue_3716_cycle.rs`: the real profile
//! root, swap, ledger, log and usage history under a temporary HOME in
//! `TMPDIR`, and a stand-in reader that answers from the test's table, so no
//! login is read, no `claude` starts and no request is made. The decision
//! clock is synthetic.

use super::tests::{DAY, STEP, cycle, private_run, reads, set, watch, week_at};
use crate::commands::profile::capacity_summary::status;
use crate::commands::profile::capacity_weight::Weights;
use crate::commands::profile::rotate::decide::Probed;
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::{
    clock, fleet, reporter,
};
use crate::commands::profile::rotate::history::capacity_figures;
use crate::commands::profile::rotate::settings::ModelSet;
use crate::commands::profile::usage_history::{self, Entry, Point, Spent, Writer};
use crate::commands::profile::usage_parse::UsageWindow;
use serde_json::json;
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;

const HOUR: i64 = 3600;

/// A `profile usage` line at `at` that read `work`, `spare` and `alder` at
/// the given week figures, each week resetting at `reset`.
fn usage_line(at: i64, figures: [(&str, u8); 3], reset: i64) -> Entry {
    let point = |w| Point {
        s: Some(10),
        w,
        w_reset: Some(reset),
        s_reset: None,
        observed_at: Some(at),
        no_session_limit: false,
        passive: false,
    };
    Entry {
        at,
        profiles: figures
            .iter()
            .map(|(who, w)| (who.to_string(), point(*w)))
            .collect(),
        by: Some(Writer::Usage),
        unknown: Vec::new(),
        spent: BTreeMap::new(),
    }
}

#[test]
fn a_login_skipped_as_spent_is_recorded_spent_and_counted_with_no_room() {
    let f = fleet(&["alder"], &[]);
    private_run(&f, |t0| {
        let reset = t0 + 3 * DAY;
        // Five hours before the watch, `profile usage` read `work` at 10,
        // `spare` at 30 and `alder` at 50. In the watch `work` reads 20 and
        // `spare` 30 (`private_run`), and `alder` 99, above the 95 ceiling.
        let dir = f.e.root.join(".auto-switch.d");
        fs::create_dir_all(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        let earlier = usage_line(
            t0 - 5 * HOUR,
            [("work", 10), ("spare", 30), ("alder", 50)],
            reset,
        );
        usage_history::append_with(&f.e.root, &earlier, clock(), None).unwrap();
        set("alder", week_at(99.0, reset));

        let mut c = watch(&f, reporter());
        let times = [t0, t0 + STEP, t0 + 2 * STEP, t0 + 7 * STEP];
        for (i, t) in times.into_iter().enumerate() {
            cycle(&mut c, t, i == 2);
        }
        assert_eq!(reads("alder"), 1, "read once, then skipped as spent");

        let (entries, warning) = usage_history::read_all(&f.e.root, clock());
        assert_eq!(warning, None);
        let ats: Vec<i64> = entries.iter().map(|e| e.at).collect();
        assert_eq!(
            ats,
            [&[t0 - 5 * HOUR][..], &times].concat(),
            "one line a cycle"
        );
        // The cycle that read it holds its reading.
        assert_eq!(entries[1].profiles["alder"].w, 99);
        assert!(entries[1].spent.is_empty());
        // Each cycle that skipped it holds it as spent until its week resets,
        // the last one 420 s after the reading, past the 300 s a carried
        // reading may be recorded as a point.
        let mark = Spent {
            until: reset,
            w_after: 0,
        };
        for e in &entries[2..] {
            assert_eq!(e.spent.get("alder"), Some(&mark), "at {}", e.at);
            assert!(!e.profiles.contains_key("alder"), "at {}", e.at);
            assert!(!e.unknown.iter().any(|n| n == "alder"), "at {}", e.at);
            assert!(e.unknown.is_empty(), "every login is known at {}", e.at);
        }

        // `alder` is in N with no headroom and is not usable or unknown:
        // 80 + 70 + 0 points of 3 logins. The rate keeps `alder`'s rise from
        // 50 to 99 while it was read, beside `work`'s 10 points, since the
        // `profile usage` line 5 h 7 min before the newest: 0.115
        // login-weeks an hour and about 13 hours. Leaving that rise out
        // would give `work`'s 0.0195 an hour alone, about 77 hours.
        let last = t0 + 7 * STEP;
        assert_eq!(
            capacity_figures(&f.e.root, last + 60),
            json!({
                "n": 3, "headroom": 1.5, "usable": 2, "unknown": [],
                "older": 0, "oldest": null, "runway_from": "counted",
                "rate": 0.115, "runway_h": 13.0, "beyond_24h": false, "lowest": null,
            })
        );
        // The cycle that read `alder` at 99 had the same rise in five hours:
        // 0.118 an hour, and its 1.51 login-weeks lasted about 13 hours too.
        // Marking the login spent does not lengthen the runway.
        let read = status(&entries[1], &entries[..1], &Weights::default(), 95).figures();
        assert_eq!(
            (&read["headroom"], &read["rate"], &read["runway_h"]),
            (&json!(1.51), &json!(0.118), &json!(12.8)),
            "{read}"
        );
    });
}

/// A kept reading with the all-models week at `week`% until `week_reset`
/// (or no all-models week) and a `Fable` week at `fable`% until
/// `fable_reset`.
fn kept(week: Option<(f64, i64)>, fable: Option<(f64, i64)>) -> Probed {
    let mut p = week_at(week.map_or(0.0, |(w, _)| w), week.map_or(0, |(_, r)| r));
    if week.is_none() {
        p.windows.week = None;
    }
    p.set_model_weeks(
        fable
            .into_iter()
            .map(|(used, reset)| UsageWindow {
                label: "Fable".into(),
                used_percentage: used,
                resets_text: None,
                resets_at: Some(reset),
                observed_at: None,
            })
            .collect(),
    );
    p
}

#[test]
fn the_mark_is_the_last_spending_reset_and_the_week_still_used_then() {
    let s = reporter();
    let now = 1_000_000;
    let (soon, later) = (now + HOUR, now + 2 * DAY);
    let mark = |p: &Probed| super::mark(p, &s, now);
    let spent = |until, w_after| Some(Spent { until, w_after });
    // The all-models week is spent and resets first; the Fable week later.
    let both = kept(Some((99.0, soon)), Some((100.0, later)));
    assert_eq!(mark(&both), spent(later, 0));
    // Only the Fable week is spent; the all-models week resets after it.
    assert_eq!(
        mark(&kept(Some((40.4, later)), Some((100.0, soon)))),
        spent(soon, 40)
    );
    assert_eq!(
        mark(&kept(Some((40.5, later)), Some((100.0, soon)))),
        spent(soon, 41)
    );
    // No all-models week: nothing is known to come back.
    assert_eq!(mark(&kept(None, Some((100.0, soon)))), spent(soon, 100));
    // The all-models week alone, spent until its own reset.
    assert_eq!(mark(&kept(Some((100.0, later)), None)), spent(later, 0));
    // Nothing spending: no mark.
    assert_eq!(
        mark(&kept(Some((95.0, later)), None)),
        None,
        "at the ceiling"
    );
    assert_eq!(mark(&kept(Some((99.0, now)), None)), None, "reset already");
    let mut ignored = reporter();
    ignored.overflow_ignores_model_week = ModelSet::of(&["Fable"]);
    let fable_only = kept(Some((40.0, later)), Some((100.0, soon)));
    assert_eq!(
        super::mark(&fable_only, &ignored, now),
        None,
        "a named model"
    );
}
