//! Issue #3717: the `capacity:` line of `rotate status` counts every login
//! the newest history entry names.
//!
//! Contract (docs/reference/profile-command.md, "Capacity line"):
//! - A login the newest entry read counts from that reading, and one it
//!   marks spent counts as spent: in `N` and the weight total, with no
//!   headroom and not usable. A spent login keeps in the rate the rise its
//!   readings in the window show, up to its last reading, and adds none
//!   after it, so a login read at 100% and the same login marked spent give
//!   the same figures. A rotator line is the start of the rate only when it
//!   names each spent login with a reading or a spent mark.
//! - Any other login it names counts from the newest earlier entry that
//!   holds a point for it, unless that point's week reset at or before the
//!   newest entry's time, or as spent from an earlier mark still running. A
//!   mark that has run out is passed over. With neither it is unknown, in no
//!   figure. The line gives how many logins came from an earlier entry and
//!   the time of the oldest such reading.
//! - The runway comes from the counted figures unless a login counted from
//!   an earlier entry had room, or the newest entry is a rotator line that
//!   left out a login now unknown; then it comes from the newest entry that
//!   read every login, the newest itself included, within six hours.
//! - Profiles in the exclude list are counted nowhere.
//!
//! Each test checks the figures (`capacity_summary::Status::figures`), not
//! the wording. Those that read a history write it into a scratch profile
//! root under `TMPDIR` (`tests_swap::env`) and read it with
//! `history::capacity_figures`, which reads the history, the weights file
//! and the exclude list only, as the line does.

use super::super::tests_swap::{Env, env, n};
use super::capacity_figures;
use crate::commands::profile::auto_switch::config::{self, ReadMode};
use crate::commands::profile::capacity_summary::{Inputs, compute, status};
use crate::commands::profile::capacity_weight::Weights;
use crate::commands::profile::usage_history::{self, Entry, Point, Snapshot, Spent, Writer};
use serde_json::json;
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
    assert_eq!(
        capacity_figures(&e.root, T + 60),
        json!({
            "n": 47, "headroom": 32.2, "usable": 47, "unknown": [],
            "older": 32, "oldest": "2026-10-30T13:15:00Z",
            "runway_from": "2026-10-30T12:15:00Z",
            "rate": 0.783, "runway_h": 48.0, "beyond_24h": false, "lowest": null,
        })
    );
}

#[test]
fn a_cycle_that_marked_32_of_47_logins_spent_counts_them_with_no_room_and_their_rise() {
    let e = env();
    let (first, mid, last) = (logins(1, 15), logins(16, 31), logins(32, 47));
    write_history(
        &e,
        &[
            line(
                T - 6 * HOUR,
                Writer::Usage,
                &[(&first, 30), (&mid, 30), (&last, 90)],
                &[],
                &[],
            ),
            // The watch read every login an hour ago: `mid` with its
            // all-models week at 35 (a per-model week spent), `last` at 100.
            line(
                T - HOUR,
                Writer::Rotate,
                &[(&first, 38), (&mid, 35), (&last, 100)],
                &[],
                &[],
            ),
            // Then it skipped the 32 as spent.
            line(
                T,
                Writer::Rotate,
                &[(&first, 40)],
                &[],
                &[
                    (&mid, mark(T + 12 * HOUR, 35)),
                    (&last, mark(T + 3 * DAY, 0)),
                ],
            ),
        ],
    );
    // Headroom and usable come from the 15 read logins only: 900 points of
    // 47. The rate keeps the rise each spent login showed while it was
    // read: 15 x 10 + 16 x 5 + 16 x 10 = 390 points in 6 h, 0.65
    // login-weeks an hour. The room goes from 9.00 to 1.20 by the 12 h
    // mark, when the 16 marked until then give back 0.65 each (their weeks
    // still hold 35%); the other 16 come back after 24 h. The room lasts the
    // 24 h, lowest 1.20. With the 32 left out of the rate it would be the
    // 15's 0.25 an hour, lowest 6.00; with no renewal, the room would last
    // about 14 hours.
    assert_eq!(
        capacity_figures(&e.root, T + 60),
        json!({
            "n": 47, "headroom": 9.0, "usable": 15, "unknown": [],
            "older": 0, "oldest": null, "runway_from": "counted",
            "rate": 0.65, "runway_h": null, "beyond_24h": true, "lowest": 1.2,
        })
    );
}

#[test]
fn a_login_read_at_100_and_the_same_login_marked_spent_give_the_same_figures() {
    let (a, b) = (names(&["a"]), names(&["b"]));
    // `a` rises 20 points in 6 h; `b` rises from 30 to 100 and is then
    // read at 100 again, or marked spent until its week resets.
    let earlier = [
        line(T - 6 * HOUR, Writer::Usage, &[(&a, 40), (&b, 30)], &[], &[]),
        line(
            T - 2 * HOUR,
            Writer::Rotate,
            &[(&a, 50), (&b, 100)],
            &[],
            &[],
        ),
    ];
    let read = line(T, Writer::Rotate, &[(&a, 60), (&b, 100)], &[], &[]);
    let marked = line(
        T,
        Writer::Rotate,
        &[(&a, 60)],
        &[],
        &[(&b, mark(T + 3 * DAY, 0))],
    );
    let weights = Weights::default();
    let figures = |newest: &Entry| status(newest, &earlier, &weights, 95).figures();
    // 20 + 70 points in 6 h, 0.15 login-weeks an hour, and 0.40 left:
    // about 2.7 hours. Without `b`'s rise it would be `a`'s 20 points
    // alone, about 12 hours.
    let want = json!({
        "n": 2, "headroom": 0.4, "usable": 1, "unknown": [],
        "older": 0, "oldest": null, "runway_from": "counted",
        "rate": 0.15, "runway_h": 2.7, "beyond_24h": false, "lowest": null,
    });
    assert_eq!(figures(&read), want, "read at 100");
    assert_eq!(figures(&marked), want, "marked spent");
}

#[test]
fn a_rotator_line_that_left_a_spent_login_out_is_no_start_of_the_rate() {
    let (a, b) = (names(&["a"]), names(&["b"]));
    let newest = line(
        T,
        Writer::Rotate,
        &[(&a, 50)],
        &[],
        &[(&b, mark(T + 3 * DAY, 0))],
    );
    let weights = Weights::default();
    let rate = |earlier: &[Entry]| {
        let f = status(&newest, earlier, &weights, 95).figures();
        (f["rate"].clone(), f["runway_h"].clone())
    };
    // Six hours ago the cycle skipped `b` as busy: its use since is not
    // seen, so that line is no start and the runway is unknown, not `a`'s
    // 0.50 login-weeks at its 10 points in 6 h, 30 hours.
    let busy = line(T - 6 * HOUR, Writer::Rotate, &[(&a, 40)], &[&b], &[]);
    assert_eq!(rate(&[busy]), (json!(null), json!(null)));
    // A line that already marked `b` spent is a start, and `b` adds no use.
    let spent = line(
        T - 6 * HOUR,
        Writer::Rotate,
        &[(&a, 40)],
        &[],
        &[(&b, mark(T + 3 * DAY, 0))],
    );
    assert_eq!(rate(&[spent]), (json!(0.017), json!(30.0)));
}

#[test]
fn a_profile_usage_line_with_a_failed_read_gives_its_own_runway() {
    let e = env();
    let (a, b, c) = (names(&["a"]), names(&["b"]), names(&["c"]));
    write_history(
        &e,
        &[
            line(
                T - 5 * HOUR,
                Writer::Usage,
                &[(&a, 20), (&b, 30), (&c, 40)],
                &[],
                &[],
            ),
            // `profile usage` now: `c` answered HTTP 429.
            line(T, Writer::Usage, &[(&a, 30), (&b, 45)], &[&c], &[]),
        ],
    );
    // `c` counts from its 5 h old reading at 40%: 70 + 55 + 60 points of 3.
    // It had room, so the runway is not the counted one. The newest entry
    // tried every login, so the runway is its own, from `a` and `b`: 25
    // points in 5 h, 0.05 login-weeks an hour, and 1.25 left, 25 hours.
    assert_eq!(
        capacity_figures(&e.root, T + 60),
        json!({
            "n": 3, "headroom": 1.85, "usable": 3, "unknown": [],
            "older": 1, "oldest": "2026-10-30T11:15:00Z",
            "runway_from": "2026-10-30T16:15:00Z",
            "rate": 0.05, "runway_h": 25.0, "beyond_24h": false, "lowest": null,
        })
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
        line: 95.into(),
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
    // The spent logins' weights are in the total: 1 for a, 2 for b and 1
    // each for c and d. Only a adds to the weighted headroom.
    assert_eq!(v["weighted_headroom_login_weeks"], 0.6);
    assert_eq!(s.weight_total(), 5.0);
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
    // The newest entry is a rotator line that left out logins now unknown,
    // so the runway is that of the newest entry that read every login, the
    // 14:15 one, which has an hour of history: too little for a rate.
    assert_eq!(
        capacity_figures(&e.root, T + 60),
        json!({
            "n": 1, "headroom": 0.5, "usable": 1,
            "unknown": ["ended", "ended-early", "never"],
            "older": 0, "oldest": null, "runway_from": "2026-10-30T14:15:00Z",
            "rate": null, "runway_h": null, "beyond_24h": false, "lowest": null,
        })
    );
}

#[test]
fn a_busy_login_with_no_reading_of_this_week_does_not_lengthen_the_runway() {
    let e = env();
    let (idle, busy) = (names(&["idle"]), names(&["busy"]));
    // `busy` runs a session the whole time, so the rotator never probes it.
    // `idle` moves by one point in the last six hours.
    let cycles = [
        line(T - 3 * HOUR, Writer::Rotate, &[(&idle, 10)], &[&busy], &[]),
        line(T, Writer::Rotate, &[(&idle, 11)], &[&busy], &[]),
    ];
    // In both histories `busy` is unknown now and in no figure, and the
    // `profile usage` line six hours ago is the start of the rate. A runway
    // from the counted figures would be `idle`'s 0.89 login-weeks at its
    // 0.0017 an hour, about 534 hours, while `busy` is being used up. The
    // runway is that of the 10:15 line, which read every login.
    let want = |rate: serde_json::Value, runway_h: serde_json::Value| {
        json!({
            "n": 1, "headroom": 0.89, "usable": 1, "unknown": ["busy"],
            "older": 0, "oldest": null, "runway_from": "2026-10-30T10:15:00Z",
            "rate": rate, "runway_h": runway_h, "beyond_24h": false, "lowest": null,
        })
    };

    // `busy` was added after the last line that read every login, and has
    // never been read. That line has no history for a rate.
    let never = line(T - 6 * HOUR, Writer::Usage, &[(&idle, 10)], &[], &[]);
    write_history(&e, &[never, cycles[0].clone(), cycles[1].clone()]);
    assert_eq!(
        capacity_figures(&e.root, T + 60),
        want(json!(null), json!(null)),
        "never read"
    );

    // `busy` was read rising from 0% to 50%, and that week reset an hour
    // ago. Its old reading says nothing of the week now running.
    let ended = |at: i64, w_idle: u8, w_busy: u8| {
        let mut x = line(at, Writer::Usage, &[(&idle, w_idle)], &[], &[]);
        let p = Point {
            w_reset: Some(T - HOUR),
            ..pt(at, w_busy)
        };
        x.profiles.insert("busy".to_string(), p);
        x
    };
    write_history(
        &e,
        &[
            ended(T - 12 * HOUR, 9, 0),
            ended(T - 6 * HOUR, 10, 50),
            cycles[0].clone(),
            cycles[1].clone(),
        ],
    );
    // The 10:15 line: 1 + 50 points in 6 h, 0.085 login-weeks an hour, and
    // 1.40 left. Five hours on, 0.975 is left and `busy`'s week gives back
    // 0.50; 1.475 more lasts about 17.4 hours, about 22.4 in all.
    assert_eq!(
        capacity_figures(&e.root, T + 60),
        want(json!(0.085), json!(22.4)),
        "read only in an ended week"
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
    // 1 h old mark: 50 + 60 points of 3. `came-back` had room, so the
    // runway is the 15:15 entry's, which has no history for a rate.
    assert_eq!(
        capacity_figures(&e.root, T + 60),
        json!({
            "n": 3, "headroom": 1.1, "usable": 2, "unknown": ["lapsed"],
            "older": 2, "oldest": "2026-10-30T14:15:00Z",
            "runway_from": "2026-10-30T15:15:00Z",
            "rate": null, "runway_h": null, "beyond_24h": false, "lowest": null,
        })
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
    // Counted, `spare` is spent: `work`'s 60 points of 2 logins.
    for (x, older_count) in newest.iter().zip([1, 0]) {
        write_history(&e, &[older[0].clone(), older[1].clone(), x.clone()]);
        let before = capacity_figures(&e.root, T + 60);
        let seen = (&before["n"], &before["headroom"], &before["usable"]);
        assert_eq!(
            seen,
            (&json!(2), &json!(0.6), &json!(1)),
            "seeded: {before}"
        );
        assert_eq!(before["older"], older_count, "seeded: {before}");
    }
    exclude(&e, "spare");
    for x in &newest {
        write_history(&e, &[older[0].clone(), older[1].clone(), x.clone()]);
        assert_eq!(
            capacity_figures(&e.root, T + 60),
            json!({
                "n": 1, "headroom": 0.6, "usable": 1, "unknown": [],
                "older": 0, "oldest": null, "runway_from": "counted",
                "rate": null, "runway_h": null, "beyond_24h": false, "lowest": null,
            })
        );
    }
}
