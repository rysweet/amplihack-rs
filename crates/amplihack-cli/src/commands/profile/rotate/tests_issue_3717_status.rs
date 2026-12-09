//! Issue #3717: the `capacity:` line of `rotate status` counts every login
//! the newest history entry names.
//!
//! Contract (docs/reference/profile-command.md, "Capacity line"):
//! - A login the newest entry read counts from that reading, and one it
//!   marks spent counts as spent: in `N` and the weight total, with no
//!   headroom, not usable and with no rise in use.
//! - Any other login it names counts from the newest earlier entry that
//!   holds a point for it, unless that point's week reset at or before the
//!   newest entry's time, or as spent from an earlier mark still running. A
//!   mark that has run out is passed over. With neither it is unknown, in no
//!   figure. The line says how many logins came from an earlier entry and
//!   the age of the oldest such reading, and never says "left out".
//! - The runway comes from the merged figures unless a login counted from
//!   an earlier entry had room; then it comes from the newest entry within
//!   six hours that read every login.
//! - Profiles in the exclude list are counted nowhere.
//!
//! Each test writes a history into a scratch profile root under `TMPDIR`
//! (`tests_swap::env`) and reads the line with `history::capacity_line`,
//! which reads the history, the weights file and the exclude list only.

use super::super::tests_swap::{Env, env, n};
use super::capacity_line;
use crate::commands::profile::auto_switch::config::{self, ReadMode};
use crate::commands::profile::capacity_summary::{Inputs, compute};
use crate::commands::profile::capacity_weight::Weights;
use crate::commands::profile::usage_history::{self, Entry, Point, Snapshot, Spent, Writer};
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;

/// 2026-10-30T16:15:00Z.
const T: i64 = 1_793_376_900;
const HOUR: i64 = 3600;
const DAY: i64 = 86_400;

/// `login-<from>` to `login-<to>`, invented names.
fn logins(from: usize, to: usize) -> Vec<String> {
    (from..=to).map(|i| format!("login-{i:02}")).collect()
}

/// A reading taken at `at`, the session at 10% and the week at `w`%,
/// resetting three days after `T`.
fn pt(at: i64, w: u8) -> Point {
    Point {
        s: Some(10),
        w,
        w_reset: Some(T + 3 * DAY),
        s_reset: None,
        observed_at: Some(at),
        no_session_limit: false,
        passive: false,
    }
}

fn line(
    at: i64,
    by: Writer,
    points: &[(&[String], u8)],
    unknown: &[&[String]],
    spent: &[(&[String], Spent)],
) -> Entry {
    let mut profiles = BTreeMap::new();
    for (names, w) in points {
        for name in names.iter() {
            profiles.insert(name.clone(), pt(at, *w));
        }
    }
    let mut marks = BTreeMap::new();
    for (names, m) in spent {
        for name in names.iter() {
            marks.insert(name.clone(), *m);
        }
    }
    Entry {
        at,
        profiles,
        by: Some(by),
        unknown: unknown.iter().flat_map(|n| n.iter().cloned()).collect(),
        spent: marks,
    }
}

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

fn mark(until: i64, w_after: u8) -> Spent {
    Spent { until, w_after }
}

fn write_history(e: &Env, entries: &[Entry]) {
    let dir = e.root.join(".auto-switch.d");
    fs::create_dir_all(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    let file = dir.join(usage_history::FILE);
    let body: String = entries
        .iter()
        .map(|x| format!("{}\n", usage_history::to_line(x)))
        .collect();
    fs::write(&file, body).unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
}

fn exclude(e: &Env, name: &str) {
    config::update(&e.root, ReadMode::Editable, |c| {
        c.exclude.push(n(name));
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_cycle_that_read_15_of_47_logins_counts_all_47_from_their_last_good_readings() {
    let e = env();
    let (first, mid, last) = (logins(1, 15), logins(16, 31), logins(32, 47));
    let all = [first.clone(), mid.clone(), last.clone()].concat();
    write_history(
        &e,
        &[
            // `profile usage` read every login 10 h and 4 h ago: 10 points
            // each in 6 h, 0.783 login-weeks an hour, and 37.6 left at the
            // second, about 48 hours.
            line(T - 10 * HOUR, Writer::Usage, &[(&all, 10)], &[], &[]),
            line(T - 4 * HOUR, Writer::Usage, &[(&all, 20)], &[], &[]),
            // Rotator cycles that read some logins only.
            line(
                T - 3 * HOUR,
                Writer::Rotate,
                &[(&first, 25), (&last, 25)],
                &[&mid],
                &[],
            ),
            line(
                T - 2 * HOUR,
                Writer::Rotate,
                &[(&first, 30), (&mid, 30)],
                &[&last],
                &[],
            ),
            line(T, Writer::Rotate, &[(&first, 40)], &[&mid, &last], &[]),
        ],
    );
    // 15 at 40, 16 at 30 (2 h old) and 16 at 25 (3 h old): 900 + 1120 +
    // 1200 points of 47 logins. The 32 had room, so the runway is the
    // 12:15 entry's.
    let got = capacity_line(&e.root, T + 60);
    assert_eq!(
        got,
        "capacity: headroom 32.20 login-weeks of 47 (69%), usable 47 of 47 logins, \
         32 from older readings (oldest 3h old), \
         runway ~48 h from the 2026-10-30T12:15:00Z entry \
         (as of 2026-10-30T16:15:00Z, 1m ago, rotate cycle)"
    );
    assert!(!got.contains("left out"), "{got}");
}

#[test]
fn a_cycle_that_marked_32_of_47_logins_spent_counts_them_with_no_room() {
    let e = env();
    let (first, mid, last) = (logins(1, 15), logins(16, 31), logins(32, 47));
    let all = [first.clone(), mid.clone(), last.clone()].concat();
    write_history(
        &e,
        &[
            line(T - 6 * HOUR, Writer::Usage, &[(&all, 30)], &[], &[]),
            line(
                T,
                Writer::Rotate,
                &[(&first, 40)],
                &[],
                &[
                    (&mid, mark(T + 12 * HOUR, 40)),
                    (&last, mark(T + 2 * DAY, 0)),
                ],
            ),
        ],
    );
    // Headroom and usable come from the 15 read logins only: 900 points of
    // 47. The rate is theirs alone, 150 points in 6 h, 0.25 login-weeks an
    // hour, though the 32 were at 30 six hours ago too. The room goes from
    // 9.00 to 6.00 by the 12 h mark, when the 16 marked until then give
    // back 0.60 each (their weeks still hold 40%); the other 16 come back
    // after 24 h. The room lasts the 24 h, lowest 6.00.
    let got = capacity_line(&e.root, T + 60);
    assert_eq!(
        got,
        "capacity: headroom 9.00 login-weeks of 47 (19%), usable 15 of 47 logins, \
         runway beyond 24 h (lowest 6.00 login-weeks) \
         (as of 2026-10-30T16:15:00Z, 1m ago, rotate cycle)"
    );
}

#[test]
fn a_spent_login_counts_in_n_with_no_room_and_gives_back_its_week_at_until() {
    let current = Snapshot {
        at: T,
        points: BTreeMap::from([("a".to_string(), pt(T, 40))]),
        unknown: Vec::new(),
        spent: BTreeMap::from([
            ("b".to_string(), mark(T + HOUR, 40)),
            ("c".to_string(), mark(T + 2 * HOUR, 100)),
            ("d".to_string(), mark(T + 2 * DAY, 0)),
        ]),
    };
    let weights = Weights::from_pairs(&[("b", 2.0)]);
    let s = compute(&Inputs {
        current: &current,
        weights: &weights,
        threshold: 95,
        history: &[],
        now: T,
    });
    let v = serde_json::to_value(&s).unwrap();
    assert_eq!(v["valid_readings"], 4);
    assert_eq!(v["usable_now"], 1);
    assert_eq!(v["weekly_headroom_login_weeks"], 0.6);
    assert_eq!(v["weekly_headroom_pct"], 15.0);
    // Weight 2 for b: 2 x (100 - 40) / 100. c's week is still full at its
    // `until` and d's is beyond 24 h, so neither gives anything back.
    assert_eq!(
        v["weekly_resets_next_24h"],
        serde_json::json!([{"at": "2026-10-30T17:15:00Z", "profile": "b", "restores": 1.2}])
    );
    assert!(
        s.status_line(T, T, None, None).starts_with(
            "capacity: headroom 0.60 login-weeks of 4 (15%)   [weighted: 0.60 of 5.00]"
        ),
        "the spent logins' weights are in the total"
    );
}

#[test]
fn a_login_never_read_or_read_only_in_an_ended_week_is_unknown() {
    let e = env();
    let ended = |at: i64, reset: i64| {
        let mut x = line(at, Writer::Rotate, &[], &[], &[]);
        for name in ["ended", "ended-early"] {
            let p = Point {
                w_reset: Some(reset),
                ..pt(at, 30)
            };
            x.profiles.insert(name.to_string(), p);
        }
        x
    };
    write_history(
        &e,
        &[
            ended(T - 3 * HOUR, T - HOUR),
            // The newer reading decides: its week reset at exactly `T`.
            {
                let mut x = ended(T - 2 * HOUR, T);
                x.profiles.remove("ended-early");
                x
            },
            line(
                T,
                Writer::Rotate,
                &[(&names(&["a"]), 50)],
                &[&names(&["never", "ended", "ended-early"])],
                &[],
            ),
        ],
    );
    assert_eq!(
        capacity_line(&e.root, T + 60),
        "capacity: headroom 0.50 login-weeks of 1 (50%), usable 1 of 1 logins, 3 unknown, \
         runway unknown (as of 2026-10-30T16:15:00Z, 1m ago, rotate cycle)"
    );
}

#[test]
fn a_spent_mark_that_has_run_out_is_passed_over() {
    let e = env();
    let a = names(&["a"]);
    write_history(
        &e,
        &[
            line(
                T - 2 * HOUR,
                Writer::Rotate,
                &[(&a, 50), (&names(&["came-back"]), 40)],
                &[],
                &[],
            ),
            line(
                T - HOUR,
                Writer::Rotate,
                &[(&a, 50)],
                &[],
                &[
                    (&names(&["lapsed", "came-back"]), mark(T - 60, 0)),
                    (&names(&["still"]), mark(T + 2 * DAY, 0)),
                ],
            ),
            line(
                T,
                Writer::Rotate,
                &[(&a, 50)],
                &[&names(&["lapsed", "came-back", "still"])],
                &[],
            ),
        ],
    );
    // `lapsed` has nothing older than its run-out mark: unknown. `came-back`
    // counts from its 2 h old reading at 40%, and `still` as spent from the
    // 1 h old mark. `came-back` had room, so the runway is the 15:15
    // entry's, which has no history for a rate.
    assert_eq!(
        capacity_line(&e.root, T + 60),
        "capacity: headroom 1.10 login-weeks of 3 (37%), usable 2 of 3 logins, 1 unknown, \
         2 from older readings (oldest 2h old), runway unknown \
         (as of 2026-10-30T16:15:00Z, 1m ago, rotate cycle)"
    );
}

#[test]
fn an_excluded_profile_with_an_older_reading_or_a_spent_mark_is_counted_nowhere() {
    let e = env();
    let (work, spare) = (names(&["work"]), names(&["spare"]));
    let older = [
        line(
            T - 2 * HOUR,
            Writer::Usage,
            &[(&work, 40), (&spare, 0)],
            &[],
            &[],
        ),
        line(
            T - HOUR,
            Writer::Rotate,
            &[(&work, 40)],
            &[],
            &[(&spare, mark(T + 2 * DAY, 0))],
        ),
    ];
    // The newest entry names `spare` as unknown, then as spent.
    let newest = [
        line(T, Writer::Rotate, &[(&work, 40)], &[&spare], &[]),
        line(
            T,
            Writer::Rotate,
            &[(&work, 40)],
            &[],
            &[(&spare, mark(T + 2 * DAY, 0))],
        ),
    ];
    for x in &newest {
        write_history(&e, &[older[0].clone(), older[1].clone(), x.clone()]);
        let before = capacity_line(&e.root, T + 60);
        assert!(
            before.starts_with("capacity: headroom 0.60 login-weeks of 2 (30%), usable 1 of 2"),
            "seeded: {before}"
        );
    }
    exclude(&e, "spare");
    for x in &newest {
        write_history(&e, &[older[0].clone(), older[1].clone(), x.clone()]);
        assert_eq!(
            capacity_line(&e.root, T + 60),
            "capacity: headroom 0.60 login-weeks of 1 (60%), usable 1 of 1 logins, \
             runway unknown (as of 2026-10-30T16:15:00Z, 1m ago, rotate cycle)"
        );
    }
}
