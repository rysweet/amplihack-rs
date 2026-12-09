//! Issue #3717: the usage history's `spent` key.
//!
//! Contract (docs/reference/profile-command.md, "Usage history"):
//! - `spent` maps a login name to `{"reset_in": <seconds above 0>,
//!   "w_after": <0-100>}`, measured from the line's `at`. It is left out
//!   when empty, so a line without a spent login is written as before.
//! - A malformed value, a name that fails the name rules, a `reset_in` of 0
//!   or less, a `reset_in` that is not a whole number, or a `w_after` above
//!   100 drops that name only. A value that is not an object is ignored.
//! - A name with a point keeps the point; a name with a mark is not also
//!   unknown.
//! - A trim rewrite writes the marks again unchanged.
//!
//! Every test that writes uses a private scratch root under `TMPDIR`.

use super::usage_history::{
    Entry, FILE, Point, Spent, Writer, append_with, parse_line, read_all, to_line,
};
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;

/// 2026-10-30T16:15:00Z.
const T: i64 = 1_793_376_900;
const HOUR: i64 = 3600;
const DAY: i64 = 86_400;

fn pt(w: u8) -> Point {
    Point {
        s: Some(10),
        w,
        w_reset: Some(T + 3 * DAY),
        s_reset: None,
        observed_at: Some(T),
        no_session_limit: false,
        passive: false,
    }
}

fn rotator(at: i64, points: &[(&str, u8)], unknown: &[&str], spent: &[(&str, Spent)]) -> Entry {
    Entry {
        at,
        profiles: points
            .iter()
            .map(|(n, w)| {
                (
                    n.to_string(),
                    Point {
                        observed_at: Some(at),
                        ..pt(*w)
                    },
                )
            })
            .collect(),
        by: Some(Writer::Rotate),
        unknown: unknown.iter().map(|n| n.to_string()).collect(),
        spent: spent.iter().map(|(n, m)| (n.to_string(), *m)).collect(),
    }
}

fn mark(until: i64, w_after: u8) -> Spent {
    Spent { until, w_after }
}

#[test]
fn spent_marks_round_trip_through_a_line() {
    let e = rotator(
        T,
        &[("work", 20)],
        &["busy"],
        &[
            ("alder", mark(T + 3 * DAY, 0)),
            ("birch", mark(T + HOUR, 40)),
        ],
    );
    let line = to_line(&e);
    let v: serde_json::Value = serde_json::from_str(&line).unwrap();
    assert_eq!(
        v["spent"],
        serde_json::json!({
            "alder": {"reset_in": 3 * DAY, "w_after": 0},
            "birch": {"reset_in": HOUR, "w_after": 40},
        })
    );
    assert_eq!(parse_line(&line, T), Some(e));
}

#[test]
fn a_line_without_spent_logins_is_written_and_read_as_before() {
    // A line in the current format, written before the `spent` key existed.
    let line = r#"{"at":"2026-10-30T16:15:00Z","by":"rotate","profiles":{"work":{"s":10,"w":20,"w_reset":"2026-11-02T16:15:00Z"}},"unknown":["busy"],"observed_at_batch":true}"#;
    let e = parse_line(line, T).expect("a readable line");
    assert!(e.spent.is_empty());
    assert_eq!(e.unknown, ["busy"]);
    assert_eq!(e.profiles["work"], pt(20));
    assert_eq!(to_line(&e), line, "written back byte for byte");
}

#[test]
fn a_malformed_mark_drops_that_login_only() {
    let line = r#"{"at":"2026-10-30T16:15:00Z","by":"rotate","profiles":{},"unknown":["zero","ok"],"spent":{
        "ok":{"reset_in":60,"w_after":100},
        "zero":{"reset_in":0,"w_after":0},
        "negative":{"reset_in":-5,"w_after":0},
        "fraction":{"reset_in":1.5,"w_after":0},
        "text":{"reset_in":"60","w_after":0},
        "over":{"reset_in":60,"w_after":101},
        "no-figure":{"reset_in":60},
        "no-reset":{"w_after":0},
        "not-object":7,
        "../bad":{"reset_in":60,"w_after":0}
    }}"#
    .replace('\n', "");
    let e = parse_line(&line, T).expect("the rest of the line is kept");
    assert_eq!(
        e.spent,
        BTreeMap::from([("ok".to_string(), mark(T + 60, 100))])
    );
    assert_eq!(
        e.unknown,
        ["zero"],
        "a dropped mark leaves the name unknown"
    );
}

#[test]
fn a_spent_value_that_is_not_an_object_is_ignored() {
    for value in ["[]", "7", "\"alder\"", "null"] {
        let line = format!(
            r#"{{"at":"2026-10-30T16:15:00Z","by":"rotate","profiles":{{}},"unknown":["alder"],"spent":{value}}}"#
        );
        let e = parse_line(&line, T).expect("a readable line");
        assert!(e.spent.is_empty(), "{value}");
        assert_eq!(e.unknown, ["alder"], "{value}");
    }
}

#[test]
fn a_point_wins_over_a_mark_and_a_mark_over_unknown() {
    let line = r#"{"at":"2026-10-30T16:15:00Z","by":"rotate","profiles":{"work":{"s":10,"w":20,"w_reset":null}},"unknown":["alder"],"spent":{"work":{"reset_in":60,"w_after":0},"alder":{"reset_in":60,"w_after":0}}}"#;
    let e = parse_line(line, T).unwrap();
    assert_eq!(e.profiles["work"].w, 20);
    assert_eq!(e.spent.keys().collect::<Vec<_>>(), ["alder"]);
    assert!(e.unknown.is_empty());
}

#[test]
fn a_trim_rewrite_keeps_the_spent_marks() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().to_path_buf();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
    let state = root.join(".auto-switch.d");
    fs::create_dir(&state).unwrap();
    fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();
    // The first line is more than eight days old, so the next write rewrites
    // the file and writes each kept line again.
    let old = rotator(T - 9 * DAY, &[("work", 1)], &[], &[]);
    let kept = rotator(
        T - HOUR,
        &[("work", 20)],
        &["busy"],
        &[("alder", mark(T + 2 * DAY, 0)), ("birch", mark(T, 35))],
    );
    let body = format!("{}\n{}\n", to_line(&old), to_line(&kept));
    fs::write(state.join(FILE), body).unwrap();
    fs::set_permissions(state.join(FILE), fs::Permissions::from_mode(0o600)).unwrap();
    let newest = rotator(T, &[("work", 21)], &[], &[("alder", mark(T + 2 * DAY, 0))]);
    append_with(&root, &newest, T, None).unwrap();
    let text = fs::read_to_string(state.join(FILE)).unwrap();
    assert_eq!(text.lines().count(), 2, "the old line was trimmed: {text}");
    assert_eq!(text.lines().next(), Some(to_line(&kept).as_str()));
    let (entries, warning) = read_all(&root, T);
    assert_eq!(warning, None);
    assert_eq!(entries, [kept, newest]);
}
