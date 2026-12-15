//! Issue #3777: the approved moves the rotator holds in `~/.claude.json`,
//! through the issue #3884 merge. Each test builds the parsed file in
//! memory and reads the keys back.

use super::{APPROVED_MOVES, Counts, add_pairs, login_key};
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

/// The keys of `accounts` that can be keyed.
fn keyed(accounts: &[&Account]) -> Vec<String> {
    accounts.iter().filter_map(|a| login_key(a)).collect()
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
    let got = add_pairs(&mut v, &keyed(&[&a, &b])).unwrap();
    assert_eq!(got.added, 2);
    assert_eq!(moves(&v), vec![key("a", "b"), key("b", "a")]);
    assert_eq!(v[APPROVED_MOVES][key("a", "b")], json!(true));
    assert_eq!(v["numStartups"], json!(3), "other keys are kept");
}

#[test]
fn nothing_changes_without_a_full_identity_or_an_object() {
    let b = account("b", Some("org"));
    for odd in [
        account("a", None),
        account("b:x", Some("org")),
        account("b>x", Some("org")),
    ] {
        assert_eq!(login_key(&odd), None);
        let mut v = json!({});
        let got = add_pairs(&mut v, &keyed(&[&odd, &b])).unwrap();
        assert_eq!(got, Counts::default(), "one keyable login has no pair");
        assert_eq!(v, json!({}));
    }
    let a = account("a", Some("org"));
    let mut odd = json!({APPROVED_MOVES: [1, 2]});
    assert_eq!(
        add_pairs(&mut odd, &keyed(&[&a, &b])),
        None,
        "not an object"
    );
    assert_eq!(odd, json!({APPROVED_MOVES: [1, 2]}));
    let mut top = json!([1]);
    assert_eq!(add_pairs(&mut top, &keyed(&[&a, &b])), None);
    assert_eq!(top, json!([1]));
}

#[test]
fn a_move_onto_the_same_login_adds_nothing() {
    let a = account("a", Some("org"));
    let mut v = json!({});
    assert_eq!(
        add_pairs(&mut v, &keyed(&[&a, &a])),
        Some(Counts::default())
    );
    assert_eq!(v, json!({}));
}

#[test]
fn an_approved_pair_is_not_written_again() {
    let (a, b) = (account("a", Some("org")), account("b", Some("org")));
    let mut v = json!({});
    assert_eq!(add_pairs(&mut v, &keyed(&[&a, &b])).unwrap().added, 2);
    let again = add_pairs(&mut v, &keyed(&[&a, &b])).unwrap();
    assert_eq!(
        again,
        Counts {
            added: 0,
            present: 2
        }
    );
    assert_eq!(login_key(&a).as_deref(), Some("login:a:org"));
}
