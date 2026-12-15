//! Issue #3884: the approved account moves merged into a parsed
//! `~/.claude.json`, the keys they are built from, the rotate log's count
//! line and the daily backup. Each test builds its input in memory or in a
//! temporary folder and reads counts, keys and files back, never wording.

use super::claude_json_backup::{self, DIR, KEEP, PART};
use super::{APPROVED_MOVES, Counts, add_pairs, count_line, key_of, login_key};
use crate::commands::profile::rotate::identify::Account;
use crate::commands::profile::rotate::ledger::RotateState;
use serde_json::json;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

fn keys(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| format!("login:{n}:org")).collect()
}

fn pair(from: &str, to: &str) -> String {
    format!("login:{from}:org>login:{to}:org")
}

fn moves(v: &serde_json::Value) -> Vec<String> {
    let mut keys: Vec<String> = v[APPROVED_MOVES]
        .as_object()
        .map(|m| m.keys().cloned().collect())
        .unwrap_or_default();
    keys.sort();
    keys
}

/// The whole numbers in `line`, in order.
fn numbers(line: &str) -> Vec<usize> {
    line.split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .map(|s| s.parse().unwrap())
        .collect()
}

fn account(uuid: &str, org: Option<&str>) -> Account {
    let mut block = json!({"accountUuid": uuid, "emailAddress": format!("{uuid}@example.com")});
    if let Some(org) = org {
        block["organizationUuid"] = json!(org);
    }
    Account::from_block(&block).unwrap()
}

#[test]
fn two_logins_get_both_ordered_pairs_and_a_second_pass_adds_none() {
    let mut v = json!({"numStartups": 3});
    let got = add_pairs(&mut v, &keys(&["a", "b"]));
    assert_eq!(
        got,
        Some(Counts {
            added: 2,
            present: 0
        })
    );
    assert_eq!(moves(&v), vec![pair("a", "b"), pair("b", "a")]);
    assert_eq!(v[APPROVED_MOVES][pair("a", "b")], json!(true));
    assert_eq!(v[APPROVED_MOVES][pair("b", "a")], json!(true));
    assert_eq!(v["numStartups"], json!(3), "other keys are kept");
    let before = v.clone();
    let again = add_pairs(&mut v, &keys(&["b", "a"]));
    assert_eq!(
        again,
        Some(Counts {
            added: 0,
            present: 2
        })
    );
    assert_eq!(v, before, "a second pass changes nothing");
}

#[test]
fn existing_values_of_any_kind_are_kept_and_counted_as_present() {
    let mut v = json!({APPROVED_MOVES: {
        pair("a", "b"): true,
        pair("b", "a"): false,
        pair("a", "c"): "yes",
        "not a pair": 1,
    }});
    let got = add_pairs(&mut v, &keys(&["a", "b", "c"]));
    assert_eq!(
        got,
        Some(Counts {
            added: 3,
            present: 3
        })
    );
    assert_eq!(v[APPROVED_MOVES][pair("a", "b")], json!(true));
    assert_eq!(v[APPROVED_MOVES][pair("b", "a")], json!(false), "kept");
    assert_eq!(v[APPROVED_MOVES][pair("a", "c")], json!("yes"), "kept");
    assert_eq!(v[APPROVED_MOVES]["not a pair"], json!(1), "kept");
    for k in [pair("b", "c"), pair("c", "a"), pair("c", "b")] {
        assert_eq!(v[APPROVED_MOVES][&k], json!(true), "{k}");
    }
    assert_eq!(moves(&v).len(), 7, "nothing is removed");
}

#[test]
fn a_root_or_value_that_is_not_an_object_is_left_untouched() {
    for mut v in [
        json!([1]),
        json!("text"),
        json!({APPROVED_MOVES: [1, 2]}),
        json!({APPROVED_MOVES: true}),
        json!({APPROVED_MOVES: null}),
    ] {
        let before = v.clone();
        assert_eq!(add_pairs(&mut v, &keys(&["a", "b"])), None, "{before}");
        assert_eq!(v, before);
    }
}

#[test]
fn n_logins_give_n_times_n_minus_one_pairs() {
    for n in 0..6usize {
        let names: Vec<String> = (0..n).map(|i| format!("u{i}")).collect();
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut v = json!({});
        let got = add_pairs(&mut v, &keys(&refs)).unwrap();
        let want = n * n.saturating_sub(1);
        assert_eq!(got.added, want, "{n} logins");
        assert_eq!(got.present, 0);
        assert_eq!(moves(&v).len(), want);
        assert_eq!(
            v.get(APPROVED_MOVES).is_some(),
            want > 0,
            "the key is made only when a pair is added"
        );
    }
}

#[test]
fn a_login_named_twice_adds_no_pair_onto_itself() {
    let mut v = json!({});
    assert_eq!(
        add_pairs(&mut v, &keys(&["a", "a"])),
        Some(Counts::default())
    );
    assert_eq!(v, json!({}));
    let got = add_pairs(&mut v, &keys(&["a", "b", "a"])).unwrap();
    assert_eq!(got.added, 2);
    assert_eq!(moves(&v), vec![pair("a", "b"), pair("b", "a")]);
}

#[test]
fn a_key_needs_a_plain_account_uuid_and_an_organization() {
    assert_eq!(key_of("a", "org").as_deref(), Some("login:a:org"));
    for (uuid, org) in [
        ("a@example.com", "org"),
        ("a:x", "org"),
        ("a>x", "org"),
        ("a", "o:x"),
        ("a", "o>x"),
        ("", "org"),
        ("a", ""),
    ] {
        assert_eq!(key_of(uuid, org), None, "{uuid:?} in {org:?}");
    }
    assert_eq!(
        login_key(&account("a", Some("org"))).as_deref(),
        Some("login:a:org")
    );
    assert_eq!(login_key(&account("a", None)), None, "no organization");
    assert_eq!(login_key(&account("a>x", Some("org"))), None);
}

#[test]
fn the_count_line_holds_the_two_counts_and_no_key() {
    let line = count_line(Counts {
        added: 3,
        present: 7,
    });
    assert_eq!(numbers(&line), vec![3, 7]);
    assert!(!line.contains("login:"), "{line}");
    assert!(!line.contains('@'), "{line}");
}

/// A private profile root under a temporary folder, and its rotate state.
fn rotate_state() -> (tempfile::TempDir, RotateState) {
    let tmp = tempfile::tempdir().unwrap();
    fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let root = tmp.path().join("root");
    fs::create_dir(&root).unwrap();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
    let rs = RotateState::new(&root);
    (tmp, rs)
}

fn mode(p: &Path) -> u32 {
    fs::symlink_metadata(p).unwrap().permissions().mode() & 0o7777
}

fn backups(rs: &RotateState) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(rs.dir.join(DIR))
        .map(|r| {
            r.map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

/// 2027-01-15T08:00:00Z.
const DAY: i64 = 1_800_000_000;

#[test]
fn one_private_backup_a_day_keeps_the_first_content() {
    let (_tmp, rs) = rotate_state();
    claude_json_backup::keep(&rs, b"first", DAY).unwrap();
    claude_json_backup::keep(&rs, b"second", DAY + 3600).unwrap();
    assert_eq!(backups(&rs), vec!["2027-01-15.json".to_string()]);
    let file = rs.dir.join(DIR).join("2027-01-15.json");
    assert_eq!(fs::read(&file).unwrap(), b"first");
    assert_eq!(mode(&file), 0o600);
    assert_eq!(mode(&rs.dir.join(DIR)), 0o700);
    claude_json_backup::keep(&rs, b"third", DAY + 86_400).unwrap();
    assert_eq!(backups(&rs).len(), 2, "the next UTC day has its own");
}

#[test]
fn an_existing_backup_is_never_replaced() {
    let (_tmp, rs) = rotate_state();
    rs.ensure().unwrap();
    let dir = rs.dir.join(DIR);
    fs::create_dir(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(dir.join("2027-01-15.json"), b"kept").unwrap();
    claude_json_backup::keep(&rs, b"new", DAY).unwrap();
    assert_eq!(fs::read(dir.join("2027-01-15.json")).unwrap(), b"kept");
}

/// Ruling 6 on review round 1 of #3891: a backup is written under
/// [`PART`] and then takes its dated name, so the half-written file a
/// process killed mid-write leaves is never the day's backup. The next
/// backup replaces it, takes the dated name whole and leaves no part file.
#[test]
fn a_part_file_left_by_a_killed_write_is_never_the_days_backup() {
    let (_tmp, rs) = rotate_state();
    rs.ensure().unwrap();
    let dir = rs.dir.join(DIR);
    fs::create_dir(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(dir.join(PART), b"half").unwrap();
    claude_json_backup::keep(&rs, b"whole content", DAY).unwrap();
    assert_eq!(backups(&rs), vec!["2027-01-15.json".to_string()]);
    let file = dir.join("2027-01-15.json");
    assert_eq!(fs::read(&file).unwrap(), b"whole content");
    assert_eq!(mode(&file), 0o600);
    // A later write that day keeps the first backup and leaves no part.
    claude_json_backup::keep(&rs, b"later", DAY + 60).unwrap();
    assert_eq!(fs::read(&file).unwrap(), b"whole content");
    assert_eq!(backups(&rs), vec!["2027-01-15.json".to_string()]);
}

#[test]
fn a_backup_that_cannot_be_kept_is_reported() {
    let (_tmp, rs) = rotate_state();
    rs.ensure().unwrap();
    fs::write(rs.dir.join(DIR), b"not a folder").unwrap();
    assert!(claude_json_backup::keep(&rs, b"bytes", DAY).is_err());
    let (_tmp, rs) = rotate_state();
    rs.ensure().unwrap();
    fs::create_dir(rs.dir.join(DIR)).unwrap();
    fs::set_permissions(rs.dir.join(DIR), fs::Permissions::from_mode(0o755)).unwrap();
    assert!(
        claude_json_backup::keep(&rs, b"bytes", DAY).is_err(),
        "a folder others can read is refused"
    );
    assert!(backups(&rs).is_empty());
}

/// The backup file name for the UTC day `days` after [`DAY`].
fn day_name(days: usize) -> String {
    let at = DAY + i64::try_from(days).unwrap() * 86_400;
    let day = chrono::DateTime::from_timestamp(at, 0).unwrap();
    format!("{}.json", day.format("%Y-%m-%d"))
}

#[test]
fn a_new_day_keeps_the_newest_backups_and_removes_older_ones() {
    let (_tmp, rs) = rotate_state();
    let days = KEEP + 3;
    for d in 0..days {
        let at = DAY + i64::try_from(d).unwrap() * 86_400;
        claude_json_backup::keep(&rs, d.to_string().as_bytes(), at).unwrap();
    }
    let want: Vec<String> = (days - KEEP..days).map(day_name).collect();
    assert_eq!(backups(&rs), want);
    // A file not named as a date, and a link named as one, are left alone.
    let dir = rs.dir.join(DIR);
    fs::write(dir.join("notes.txt"), b"mine").unwrap();
    std::os::unix::fs::symlink("notes.txt", dir.join("2000-01-01.json")).unwrap();
    let at = DAY + i64::try_from(days).unwrap() * 86_400;
    claude_json_backup::keep(&rs, b"next", at).unwrap();
    let mut want: Vec<String> = (days + 1 - KEEP..=days).map(day_name).collect();
    want.extend(["2000-01-01.json".to_string(), "notes.txt".to_string()]);
    want.sort();
    assert_eq!(backups(&rs), want);
    // A second backup on the same day keeps no file and removes none.
    claude_json_backup::keep(&rs, b"again", at).unwrap();
    assert_eq!(backups(&rs), want);
}

#[test]
fn the_backup_just_written_is_kept_even_when_later_days_fill_the_folder() {
    let (_tmp, rs) = rotate_state();
    for d in 1..=KEEP {
        let at = DAY + i64::try_from(d).unwrap() * 86_400;
        claude_json_backup::keep(&rs, b"later", at).unwrap();
    }
    claude_json_backup::keep(&rs, b"today", DAY).unwrap();
    let names = backups(&rs);
    assert_eq!(names.len(), KEEP);
    assert!(names.contains(&day_name(0)), "{names:?}");
    let today = rs.dir.join(DIR).join(day_name(0));
    assert_eq!(fs::read(today).unwrap(), b"today");
}
