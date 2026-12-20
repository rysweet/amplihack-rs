//! Issue #3988, point 3: the put back after a write on the profile's side,
//! and nothing done after a write on the host side or an in-place write.
//! Shares the fixture in `tests_swap.rs`; every login is checked by inode
//! and by what each reader reads through its path.

use super::credit_link::{self, At, IN_TMP, LINK_TMP, STORAGE_LOCK};
use super::credit_link_back::{Outcome, not_acted_line, other_account_line, run};
use crate::commands::profile::rotate::ledger::{LinkJournal, LinkKind, Phase, RotateJournal};
use crate::commands::profile::rotate::swap::{RecoverOutcome, Source, swap};
use crate::commands::profile::rotate::tests_swap::{Env, LOCK, NOW, env, ino_at, n};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

fn reads(p: &Path) -> Option<u64> {
    fs::metadata(p).ok().map(|m| m.ino())
}

fn is_link(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink())
}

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

/// A writer that renames a new file over `path`, as the agent CLI does.
fn rename_write(path: &Path, text: &str) -> u64 {
    let tmp = path.with_file_name(".credentials.json.tmp.9");
    fs::write(&tmp, text).unwrap();
    // The agent CLI writes its sign-in store private to the user.
    fs::set_permissions(&tmp, std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
    fs::rename(&tmp, path).unwrap();
    ino_at(path).unwrap()
}

/// A renewed login of the account the host now reads (the fallback's),
/// marked with `marker`.
fn renewed_login(e: &Env, marker: &str) -> String {
    let mut doc: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(e.live()).unwrap()).unwrap();
    doc["renewed"] = marker.into();
    doc.to_string()
}

/// A login of an account that is not the fallback's.
fn foreign_login(e: &Env) -> String {
    let mut doc: serde_json::Value = serde_json::from_str(&renewed_login(e, "foreign")).unwrap();
    doc["task1753FakeIdentity"] =
        serde_json::json!({"accountUuid": "u-other", "emailAddress": "other@example.com"});
    doc.to_string()
}

fn put_back(e: &Env) -> Outcome {
    run(
        &e.store,
        &e.rs,
        &e.home,
        NOW + 30,
        &crate::commands::profile::rotate::cred_identity::DEFAULT_READ,
    )
    .unwrap()
}

fn no_locks_left(e: &Env) {
    for dir in [e.home.join(".claude"), e.root.join("spare")] {
        for lock in [LOCK, STORAGE_LOCK] {
            assert!(!dir.join(lock).exists(), "{lock} left in {}", dir.display());
        }
    }
}

/// Test (b): a renewal in the profile's folder is put back at the host,
/// and both readers then read the renewed login.
#[test]
fn a_profile_side_renewal_is_put_back_at_the_host_with_the_link_made_again() {
    let e = env();
    link_in(&e);
    let renewed = rename_write(&e.slot("spare"), &renewed_login(&e, "profile"));
    // Before the put back: the profile's reader has the renewed login; the
    // host still reads the older one, which is still a valid login file.
    assert_eq!(reads(&e.slot("spare")), Some(renewed));
    assert_eq!(reads(&e.live()), Some(e.t));
    assert_eq!(
        put_back(&e),
        Outcome::PutBack("credit link: put back spare link after a write in its folder".into())
    );
    assert_eq!(
        reads(&e.live()),
        Some(renewed),
        "the host reads the renewal"
    );
    assert!(!is_link(&e.live()));
    assert!(is_link(&e.slot("spare")));
    assert_eq!(reads(&e.slot("spare")), Some(renewed));
    assert_eq!(fs::metadata(e.live()).unwrap().nlink(), 1, "no spare name");
    assert_eq!(
        credit_link::load(&e.rs).unwrap().unwrap().at(),
        At::Standing
    );
    assert!(!e.home.join(".claude").join(IN_TMP).exists());
    assert!(!e.root.join("spare").join(LINK_TMP).exists());
    assert!(!e.rs.journal.exists());
    no_locks_left(&e);
}

/// Test (a): a renewal on the host side leaves the link standing and the
/// put back does nothing.
#[test]
fn a_host_side_renewal_needs_no_put_back() {
    let e = env();
    link_in(&e);
    let renewed = rename_write(&e.live(), "{\"renewed\":\"host\"}");
    assert_eq!(reads(&e.slot("spare")), Some(renewed));
    assert_eq!(put_back(&e), Outcome::Nothing);
    assert_eq!(reads(&e.live()), Some(renewed));
    assert!(is_link(&e.slot("spare")));
    assert!(!e.rs.journal.exists());
}

/// An in-place writer through the link changes the host file in place:
/// no put back.
#[test]
fn an_in_place_write_needs_no_put_back() {
    let e = env();
    link_in(&e);
    fs::write(e.slot("spare"), "{\"in\":\"place\"}").unwrap();
    assert_eq!(put_back(&e), Outcome::Nothing);
    assert_eq!(ino_at(&e.live()), Some(e.t));
    assert!(fs::read_to_string(e.live()).unwrap().contains("place"));
}

/// A link the rotator did not make, or none, is not acted on.
#[test]
fn a_missing_or_foreign_link_is_not_acted_on() {
    let e = env();
    link_in(&e);
    fs::remove_file(e.slot("spare")).unwrap();
    assert!(matches!(put_back(&e), Outcome::NotActed(_)));
    let other = e.root.join("spare").join("other.json");
    fs::write(&other, "{}").unwrap();
    std::os::unix::fs::symlink(&other, e.slot("spare")).unwrap();
    assert!(matches!(put_back(&e), Outcome::NotActed(_)));
    assert_eq!(ino_at(&e.live()), Some(e.t), "the host is untouched");
    assert!(!e.rs.journal.exists());
}

/// A plain file at the profile's path that signs in to another account is
/// not put in front of the host sessions: nothing moves and no lock is
/// taken. A file the reader cannot read defers the put back.
#[test]
fn a_foreign_login_at_the_profile_path_is_not_put_back() {
    let e = env();
    link_in(&e);
    let foreign = rename_write(&e.slot("spare"), &foreign_login(&e));
    assert_eq!(put_back(&e), Outcome::NotActed(other_account_line("spare")));
    assert_ne!(other_account_line("spare"), not_acted_line("spare"));
    assert_eq!(reads(&e.live()), Some(e.t), "the host is untouched");
    assert_eq!(fs::metadata(e.live()).unwrap().nlink(), 1);
    assert_eq!(reads(&e.slot("spare")), Some(foreign));
    assert_eq!(credit_link::load(&e.rs).unwrap().unwrap().at(), At::Plain);
    assert!(!e.rs.journal.exists());
    no_locks_left(&e);
    let unreadable = rename_write(&e.slot("spare"), "{\"no\":\"identity\"}");
    assert!(matches!(put_back(&e), Outcome::Deferred(_)));
    assert_eq!(reads(&e.live()), Some(e.t));
    assert_eq!(reads(&e.slot("spare")), Some(unreadable));
    no_locks_left(&e);
}

/// A login of the fallback's account that the ledger does not name as the
/// host's (the ledger moved on) is not put back either.
#[test]
fn a_login_the_ledger_does_not_name_live_is_not_put_back() {
    let e = env();
    link_in(&e);
    rename_write(&e.slot("spare"), &renewed_login(&e, "profile"));
    let mut ledger = e.rs.load_ledger().unwrap().unwrap();
    ledger.live = Some("work".into());
    e.rs.save_ledger(&ledger).unwrap();
    assert_eq!(put_back(&e), Outcome::NotActed(other_account_line("spare")));
    assert_eq!(reads(&e.live()), Some(e.t));
}

/// A held agent CLI lock defers the put back; nothing moves.
#[test]
fn a_held_storage_lock_defers_the_put_back() {
    let e = env();
    link_in(&e);
    let renewed = rename_write(&e.slot("spare"), &renewed_login(&e, "profile"));
    fs::create_dir(e.root.join("spare").join(STORAGE_LOCK)).unwrap();
    assert!(matches!(put_back(&e), Outcome::Deferred(_)));
    assert_eq!(reads(&e.slot("spare")), Some(renewed));
    assert_eq!(reads(&e.live()), Some(e.t));
    assert!(e.root.join("spare").join(STORAGE_LOCK).exists(), "not ours");
    assert!(!e.home.join(".claude").join(STORAGE_LOCK).exists());
    assert!(!e.home.join(".claude").join(LOCK).exists());
    assert!(!e.rs.journal.exists());
}

/// No record: nothing to do.
#[test]
fn no_record_no_put_back() {
    let e = env();
    assert_eq!(put_back(&e), Outcome::Nothing);
    e.assert_unchanged();
}

fn back_journal(e: &Env, live: u64, target: u64) -> RotateJournal {
    RotateJournal {
        from: "spare".into(),
        to: "spare".into(),
        live_ino: live,
        target_ino: target,
        identity: None,
        phase: Phase::S1,
        link: Some(LinkJournal {
            kind: LinkKind::Back,
            profile: "spare".into(),
            locks: Vec::new(),
        }),
        ..e.journal(Phase::J0)
    }
}

/// A put back stopped after its host step: recovery makes the link, and
/// both readers read the renewed login.
#[test]
fn a_put_back_stopped_after_the_host_step_is_finished_by_recovery() {
    let e = env();
    link_in(&e);
    let renewed = rename_write(&e.slot("spare"), &renewed_login(&e, "profile"));
    let tmp = e.home.join(".claude").join(IN_TMP);
    fs::hard_link(e.slot("spare"), &tmp).unwrap();
    fs::rename(&tmp, e.live()).unwrap();
    e.rs.save_journal(&back_journal(&e, e.t, renewed)).unwrap();
    assert_eq!(e.recover().unwrap(), RecoverOutcome::None);
    assert_eq!(reads(&e.live()), Some(renewed));
    assert!(is_link(&e.slot("spare")));
    assert_eq!(reads(&e.slot("spare")), Some(renewed));
    assert_eq!(
        credit_link::load(&e.rs).unwrap().unwrap().at(),
        At::Standing
    );
    assert!(!e.rs.journal.exists());
}

/// A put back stopped before its host step: recovery leaves both logins,
/// and the next put back finishes the work.
#[test]
fn a_put_back_stopped_before_the_host_step_runs_again() {
    let e = env();
    link_in(&e);
    let renewed = rename_write(&e.slot("spare"), &renewed_login(&e, "profile"));
    let tmp = e.home.join(".claude").join(IN_TMP);
    fs::hard_link(e.slot("spare"), &tmp).unwrap();
    e.rs.save_journal(&back_journal(&e, e.t, renewed)).unwrap();
    assert_eq!(e.recover().unwrap(), RecoverOutcome::None);
    assert!(!tmp.exists(), "the spare second name is removed");
    assert_eq!(reads(&e.live()), Some(e.t));
    assert_eq!(fs::metadata(e.slot("spare")).unwrap().nlink(), 1);
    assert!(matches!(put_back(&e), Outcome::PutBack(_)));
    assert_eq!(reads(&e.live()), Some(renewed));
    assert_eq!(reads(&e.slot("spare")), Some(renewed));
}
