//! Issue #3988: a change to the host login made outside the rotator while
//! the credit link stands. A host-side `/login` to another account, or
//! hand-change handling recording another profile live, must not leave the
//! session on the fallback's folder silently signed in to that login: the
//! cycle stops with guidance that names the link. A link already gone ends
//! its record. Shares the fixture in `tests_swap.rs`.

use super::credit_link;
use super::credit_link_guard::{Guard, check, removed_line, stale_line};
use crate::commands::profile::rotate::cred_identity::DEFAULT_READ;
use crate::commands::profile::rotate::identify::Account;
use crate::commands::profile::rotate::prelude::{Prelude, locked_prelude};
use crate::commands::profile::rotate::swap::{Source, swap};
use crate::commands::profile::rotate::tests_revalidate_cause::{ctx_with, log_of};
use crate::commands::profile::rotate::tests_swap::{Env, NOW, env, ino_at, n};
use std::fs;
use std::path::Path;

fn link_in(e: &Env) {
    let out = swap(
        &e.store,
        &e.rs,
        &e.home,
        Source::Profile(n("work")),
        &n("spare"),
        NOW,
    );
    assert_eq!(out.unwrap(), n("work"));
}

fn is_link(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink())
}

/// A writer that renames a new file over `path`, as `/login` does.
fn rename_write(path: &Path, text: &str) -> u64 {
    let tmp = path.with_file_name(".credentials.json.tmp.7");
    fs::write(&tmp, text).unwrap();
    fs::rename(&tmp, path).unwrap();
    ino_at(path).unwrap()
}

/// A login of an account that is not the fallback's.
fn other_account_login(e: &Env) -> String {
    let mut doc: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(e.live()).unwrap()).unwrap();
    doc["task1753FakeIdentity"] =
        serde_json::json!({"accountUuid": "u-other", "emailAddress": "other@example.com"});
    doc.to_string()
}

fn guard(e: &Env, write: bool) -> Guard {
    check(&e.rs, &e.home, &DEFAULT_READ, write).unwrap()
}

/// The link and the host as the move in left them: nothing to say.
#[test]
fn the_fallbacks_own_host_login_passes() {
    let e = env();
    link_in(&e);
    assert_eq!(guard(&e, true), Guard::Fine);
    let e = env();
    assert_eq!(guard(&e, true), Guard::Fine, "no record");
}

/// A host-side `/login` to another account lands at the host path, which
/// the link names. The rotator removes the link and its record, logs it, and
/// the cycle goes on to hand-change handling; the host login is untouched.
/// A read-only run only reports it.
#[test]
fn a_host_login_to_another_account_while_the_link_stands_removes_the_link() {
    let e = env();
    link_in(&e);
    let other = rename_write(&e.live(), &other_account_login(&e));
    let line = removed_line(
        "spare",
        "the host signs in to an account other than spare's",
    );
    assert_eq!(guard(&e, false), Guard::Removed(line.clone()));
    assert!(is_link(&e.slot("spare")), "a read-only run changes nothing");
    assert!(credit_link::load(&e.rs).unwrap().is_some());
    // Through the whole prelude: the link goes and the cycle goes on.
    let mut ctx = ctx_with(&e, |_, _| {
        Err(crate::commands::profile::ProfileError::RotateRefused(
            "not measured".into(),
        ))
    });
    let (_out, prelude) = locked_prelude(&mut ctx, false, true).unwrap();
    assert!(
        !matches!(prelude, Prelude::Inconsistent(_)),
        "the cycle went on"
    );
    let log = log_of(&e);
    assert!(log.contains(&line), "{log}");
    assert_eq!(ino_at(&e.live()), Some(other), "the host is untouched");
    assert!(
        fs::symlink_metadata(e.slot("spare")).is_err(),
        "link removed"
    );
    assert!(
        credit_link::load(&e.rs).unwrap().is_none(),
        "record removed"
    );
}

/// Hand-change handling recorded another profile live while the link
/// stands: the link and its record go, and a swap from that profile then
/// moves as any swap does.
#[test]
fn another_profile_recorded_live_while_the_link_stands_removes_the_link() {
    let e = env();
    link_in(&e);
    let mut ledger = e.rs.load_ledger().unwrap().unwrap();
    ledger.live = Some("work".into());
    e.rs.save_ledger(&ledger).unwrap();
    assert_eq!(
        guard(&e, true),
        Guard::Removed(removed_line(
            "spare",
            "the rotate ledger records profile work live"
        ))
    );
    assert!(
        fs::symlink_metadata(e.slot("spare")).is_err(),
        "link removed"
    );
    assert!(credit_link::load(&e.rs).unwrap().is_none());
    assert_eq!(guard(&e, true), Guard::Fine);
}

/// The user removed the link (or signed in again in that folder) after
/// the host moved on: the record ends, so the folder counts as having a
/// login of its own, and a read-only run only reports it.
#[test]
fn a_link_already_gone_ends_its_record() {
    for signed_in_again in [false, true] {
        let e = env();
        link_in(&e);
        rename_write(&e.live(), &other_account_login(&e));
        fs::remove_file(e.slot("spare")).unwrap();
        if signed_in_again {
            fs::write(e.slot("spare"), "{\"own\":\"login\"}").unwrap();
        }
        assert_eq!(guard(&e, false), Guard::Cleared(stale_line("spare")));
        assert!(credit_link::load(&e.rs).unwrap().is_some(), "read-only");
        assert_eq!(guard(&e, true), Guard::Cleared(stale_line("spare")));
        assert!(credit_link::load(&e.rs).unwrap().is_none());
        assert_eq!(guard(&e, true), Guard::Fine);
    }
}

/// A host login that cannot be read holds the link steps off; the record
/// and the link stay.
#[test]
fn an_unreadable_host_login_holds_the_link_steps_off() {
    let e = env();
    link_in(&e);
    let fail = |_: &Path| -> Result<Account, &'static str> { Err("transport") };
    let got = check(&e.rs, &e.home, &fail, true).unwrap();
    assert!(matches!(got, Guard::Unverified(_)), "{got:?}");
    assert!(is_link(&e.slot("spare")));
    assert!(credit_link::load(&e.rs).unwrap().is_some());
}
