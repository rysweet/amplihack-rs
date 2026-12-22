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

use super::tests::{DAY, STEP, cycle, private_run, reading, reads, set, watch, week_at};
use crate::commands::profile::capacity_summary::status;
use crate::commands::profile::capacity_weight::Weights;
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::{
    clock, fleet, reporter,
};
use crate::commands::profile::rotate::decide::{Probed, Win};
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
        // `spare` 30 (`private_run`), and `alder` 100, spent. Issue #3860:
        // a week above the 95 ceiling and below 100% is not spent.
        let dir = f.e.root.join(".auto-switch.d");
        fs::create_dir_all(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        let earlier = usage_line(
            t0 - 5 * HOUR,
            [("work", 10), ("spare", 30), ("alder", 50)],
            reset,
        );
        usage_history::append_with(&f.e.root, &earlier, clock(), None).unwrap();
        set("alder", week_at(100.0, reset));

        let mut c = watch(&f, reporter());
        let times = [t0, t0 + STEP, t0 + 2 * STEP, t0 + 7 * STEP];
        for (i, t) in times.into_iter().enumerate() {
            cycle(&mut c, t, i == 2);
            // Issue #4031: each later cycle reads it once more, in vain.
            set("alder", Probed::failed());
        }
        assert_eq!(reads("alder"), times.len());

        let (entries, warning) = usage_history::read_all(&f.e.root, clock());
        assert_eq!(warning, None);
        let ats: Vec<i64> = entries.iter().map(|e| e.at).collect();
        assert_eq!(
            ats,
            [&[t0 - 5 * HOUR][..], &times].concat(),
            "one line a cycle"
        );
        // The cycle that read it holds its reading.
        assert_eq!(entries[1].profiles["alder"].w, 100);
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
        // 50 to 100 while it was read, beside `work`'s 10 points, since the
        // `profile usage` line 5 h 7 min before the newest: 0.117
        // login-weeks an hour and about 12.8 hours. Leaving that rise out
        // would give `work`'s 0.0195 an hour alone, about 77 hours.
        let last = t0 + 7 * STEP;
        assert_eq!(
            capacity_figures(&f.e.root, last + 60),
            json!({
                "n": 3, "headroom": 1.5, "usable": 2, "unknown": [],
                "older": 0, "oldest": null, "runway_from": "counted",
                "rate": 0.117, "runway_h": 12.8, "beyond_24h": false, "lowest": null,
            })
        );
        // The cycle that read `alder` at 100 had the same rise in five hours:
        // 0.12 an hour, and its 1.5 login-weeks lasted about 12.5 hours.
        // Marking the login spent does not lengthen the runway.
        let read = status(&entries[1], &entries[..1], &Weights::default(), 95).figures();
        assert_eq!(
            (&read["headroom"], &read["rate"], &read["runway_h"]),
            (&json!(1.5), &json!(0.12), &json!(12.5)),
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
    // Issue #3860: a week above the ceiling and below 100% may be weekly
    // room, so it is not marked spent either.
    assert_eq!(
        mark(&kept(Some((99.0, later)), None)),
        None,
        "above the ceiling"
    );
    assert_eq!(mark(&kept(Some((99.0, now)), None)), None, "reset already");
    // Issue #3728: a session at or above `--session-at` is not read again
    // before its reset, but it is not spent: the week has room.
    let mut busy = kept(Some((40.0, later)), None);
    busy.windows.session = Some(Win {
        used: 90.0,
        resets_at: Some(soon),
    });
    assert_eq!(mark(&busy), None, "a session at the line alone");
    assert!(super::session_full(&busy, &s, now));
    let mut ignored = reporter();
    ignored.overflow_ignores_model_week = ModelSet::of(&["Fable"]);
    let fable_only = kept(Some((40.0, later)), Some((100.0, soon)));
    assert_eq!(
        super::mark(&fable_only, &ignored, now),
        None,
        "a named model"
    );
}

/// Issue #3728: a login the watch does not read because its kept reading
/// shows its session at or above `--session-at` is not recorded as spent:
/// its week has room. The history lists it from that reading while the
/// reading is at most 300 s old, as any carried reading, then as unknown.
#[test]
fn a_login_skipped_for_its_session_alone_is_not_recorded_spent() {
    let f = fleet(&["alder"], &[]);
    private_run(&f, |t0| {
        set(
            "alder",
            reading(Some((90.0, t0 + HOUR)), 30.0, Some(t0 + 3 * DAY)),
        );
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
        assert_eq!(entries[0].profiles["alder"].s, Some(90));
        for e in &entries {
            assert!(e.spent.is_empty(), "no spent mark at {}", e.at);
        }
        for e in &entries[1..3] {
            assert_eq!(e.profiles["alder"].w, 30, "its kept reading at {}", e.at);
        }
        let last = &entries[3];
        assert!(!last.profiles.contains_key("alder"));
        assert!(last.unknown.iter().any(|n| n == "alder"), "past 300 s");
    });
}
