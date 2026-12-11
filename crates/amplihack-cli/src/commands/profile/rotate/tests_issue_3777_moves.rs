//! Issue #3777: the approved moves the rotator holds in `~/.claude.json`.
//! Each test builds the parsed file in memory and reads the keys back.

use super::{APPROVED_MOVES, Hold, approve, held_line, login_key};
use crate::commands::profile::rotate::identify::Account;
use serde_json::json;

fn account(uuid: &str, org: Option<&str>) -> Account {
    let mut block = json!({"accountUuid": uuid, "emailAddress": format!("{uuid}@example.com")});
    if let Some(org) = org {
        block["organizationUuid"] = json!(org);
    }
    Account::from_block(&block).unwrap()
}

fn key(from: &str, to: &str) -> String {
    format!("login:{from}:org>login:{to}:org")
}

/// The plan logins `names`, as `account_moves::plan_starts` keys them.
fn plan(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| format!("login:{n}:org")).collect()
}

fn hold<'a>(from: &'a Account, plan_starts: &'a [String]) -> Hold<'a> {
    Hold { from, plan_starts }
}

fn moves(v: &serde_json::Value) -> Vec<String> {
    let mut keys: Vec<String> = v[APPROVED_MOVES]
        .as_object()
        .map(|m| m.keys().cloned().collect())
        .unwrap_or_default();
    keys.sort();
    keys
}

#[test]
fn a_move_between_two_logins_is_approved_as_claude_code_keys_it() {
    let mut v = json!({"numStartups": 3});
    let (a, b) = (account("a", Some("org")), account("b", Some("org")));
    assert_eq!(approve(&mut v, hold(&a, &plan(&["a", "b"])), &b), 1);
    assert_eq!(moves(&v), vec![key("a", "b")]);
    assert_eq!(v[APPROVED_MOVES][key("a", "b")], json!(true));
    assert_eq!(v["numStartups"], json!(3), "other keys are kept");
}

#[test]
fn a_session_moved_twice_between_plan_logins_is_approved_from_where_it_started() {
    let (a, b, c) = (
        account("a", Some("org")),
        account("b", Some("org")),
        account("c", Some("org")),
    );
    let p = plan(&["a", "b", "c"]);
    let mut v = json!({});
    approve(&mut v, hold(&a, &p), &b);
    assert_eq!(approve(&mut v, hold(&b, &p), &c), 2);
    assert_eq!(moves(&v), vec![key("a", "b"), key("a", "c"), key("b", "c")]);
    // Back to the first login: no pair from a login onto itself.
    approve(&mut v, hold(&c, &p), &a);
    assert!(!moves(&v).contains(&key("a", "a")));
    assert!(moves(&v).contains(&key("b", "a")));
    assert!(moves(&v).contains(&key("c", "a")));
}

#[test]
fn only_a_pair_that_starts_at_a_plan_login_is_carried_on() {
    // `p` is a plan login a person approved by hand; `o` is an overflow
    // login, which is not among the plan logins; `y` was refused.
    let mut v = json!({APPROVED_MOVES: {
        key("p", "a"): true,
        key("o", "a"): true,
        key("y", "a"): false,
        "not a key>login:a:org": true,
    }});
    let (a, b) = (account("a", Some("org")), account("b", Some("org")));
    assert_eq!(
        approve(&mut v, hold(&a, &plan(&["a", "b", "p", "y"])), &b),
        2
    );
    let got = moves(&v);
    assert!(got.contains(&key("p", "b")), "{got:?}");
    assert!(got.contains(&key("a", "b")), "{got:?}");
    assert!(
        !got.contains(&key("o", "b")),
        "a pair from an overflow login is not carried: {got:?}"
    );
    assert!(
        !got.contains(&key("y", "b")),
        "a refused pair is not carried"
    );
    assert!(!got.iter().any(|k| k.starts_with("not a key>login:b")));
    assert_eq!(v[APPROVED_MOVES][key("o", "a")], json!(true), "kept");
    assert_eq!(v[APPROVED_MOVES][key("y", "a")], json!(false), "kept");
}

#[test]
fn nothing_changes_without_a_full_identity_or_an_object() {
    let (a, b) = (account("a", Some("org")), account("b", Some("org")));
    let p = plan(&["a", "b"]);
    let mut v = json!({});
    let no_org = account("a", None);
    assert_eq!(approve(&mut v, hold(&no_org, &p), &b), 0, "no organization");
    assert_eq!(approve(&mut v, hold(&a, &p), &a), 0, "the same login");
    assert_eq!(
        approve(&mut v, hold(&a, &p), &account("b:x", Some("org"))),
        0
    );
    assert_eq!(
        approve(&mut v, hold(&a, &p), &account("b>x", Some("org"))),
        0
    );
    assert_eq!(v, json!({}));
    let mut odd = json!({APPROVED_MOVES: [1, 2]});
    assert_eq!(approve(&mut odd, hold(&a, &p), &b), 0, "not an object");
    assert_eq!(odd, json!({APPROVED_MOVES: [1, 2]}));
    let mut top = json!([1]);
    assert_eq!(approve(&mut top, hold(&a, &p), &b), 0);
}

#[test]
fn an_approved_pair_is_not_written_again() {
    let (a, b) = (account("a", Some("org")), account("b", Some("org")));
    let p = plan(&["a", "b"]);
    let mut v = json!({});
    assert_eq!(approve(&mut v, hold(&a, &p), &b), 1);
    assert_eq!(approve(&mut v, hold(&a, &p), &b), 0);
    assert_eq!(login_key(&a).as_deref(), Some("login:a:org"));
}

#[test]
fn the_log_line_names_the_profiles_and_no_account_id() {
    let line = held_line("work", "spare", 2);
    assert!(line.contains("work -> spare"), "{line}");
    assert!(line.contains("approvedAccountMoves"), "{line}");
    assert!(!line.contains("login:"), "{line}");
}
