//! Issue #3777: the approved moves the rotator holds in `~/.claude.json`.
//! Each test builds the parsed file in memory and reads the keys back.

use super::{APPROVED_MOVES, approve, login_key};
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
    assert!(approve(
        &mut v,
        &account("a", Some("org")),
        &account("b", Some("org"))
    ));
    assert_eq!(moves(&v), vec![key("a", "b")]);
    assert_eq!(v[APPROVED_MOVES][key("a", "b")], json!(true));
    assert_eq!(v["numStartups"], json!(3), "other keys are kept");
}

#[test]
fn a_session_moved_twice_is_approved_from_where_it_started() {
    let (a, b, c) = (
        account("a", Some("org")),
        account("b", Some("org")),
        account("c", Some("org")),
    );
    let mut v = json!({});
    approve(&mut v, &a, &b);
    approve(&mut v, &b, &c);
    assert_eq!(moves(&v), vec![key("a", "b"), key("a", "c"), key("b", "c")]);
    // Back to the first login: no pair from a login onto itself.
    approve(&mut v, &c, &a);
    assert!(!moves(&v).contains(&key("a", "a")));
    assert!(moves(&v).contains(&key("b", "a")));
    assert!(moves(&v).contains(&key("c", "a")));
}

#[test]
fn a_pair_approved_by_hand_is_carried_on_and_kept() {
    let mut v = json!({APPROVED_MOVES: {
        key("x", "a"): true,
        key("y", "a"): false,
        "not a key>login:a:org": true,
    }});
    assert!(approve(
        &mut v,
        &account("a", Some("org")),
        &account("b", Some("org"))
    ));
    let got = moves(&v);
    assert!(got.contains(&key("x", "b")), "{got:?}");
    assert!(
        !got.contains(&key("y", "b")),
        "a refused pair is not carried"
    );
    assert!(!got.iter().any(|k| k.starts_with("not a key>login:b")));
    assert_eq!(
        v[APPROVED_MOVES][key("y", "a")],
        json!(false),
        "kept as it was"
    );
}

#[test]
fn nothing_changes_without_a_full_identity_or_an_object() {
    let (a, b) = (account("a", Some("org")), account("b", Some("org")));
    let mut v = json!({});
    assert!(!approve(&mut v, &account("a", None), &b), "no organization");
    assert!(!approve(&mut v, &a, &a), "the same login");
    assert!(
        !approve(&mut v, &a, &account("b:x", Some("org"))),
        "a colon"
    );
    assert!(!approve(&mut v, &a, &account("b>x", Some("org"))), "a '>'");
    assert_eq!(v, json!({}));
    let mut odd = json!({APPROVED_MOVES: [1, 2]});
    assert!(!approve(&mut odd, &a, &b), "a value that is not an object");
    assert_eq!(odd, json!({APPROVED_MOVES: [1, 2]}));
    let mut top = json!([1]);
    assert!(!approve(&mut top, &a, &b));
}

#[test]
fn an_approved_pair_is_not_written_again() {
    let (a, b) = (account("a", Some("org")), account("b", Some("org")));
    let mut v = json!({});
    assert!(approve(&mut v, &a, &b));
    assert!(!approve(&mut v, &a, &b));
    assert_eq!(login_key(&a).as_deref(), Some("login:a:org"));
}
