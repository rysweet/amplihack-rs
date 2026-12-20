//! Issue #3988, review finding 2: the put back and the re-put in a move in
//! give the host path only a file that passes the move in's own file checks
//! (owned by this user, private to it, one name). A `0644` file, or one with
//! a second hard link, stays where it is: the put back reports not acted and
//! the move in stops as moved. Shares the fixture in `tests_swap.rs`.

use super::credit_link::{self, At, STORAGE_LOCK};
use super::credit_link_back::{Outcome, not_movable_line, run};
use super::credit_link_move::AFTER_HOST_STEP;
use crate::commands::profile::rotate::swap::{LOGIN_NOT_MOVABLE, Source, swap};
use crate::commands::profile::rotate::tests_swap::{Env, LOCK, NOW, env, ino_at, n};
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

fn is_link(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink())
}

fn mode(p: &Path) -> u32 {
    fs::symlink_metadata(p).unwrap().mode() & 0o777
}

fn nlink(p: &Path) -> u64 {
    fs::symlink_metadata(p).unwrap().nlink()
}

/// How the file a session writes at the profile's path is left.
#[derive(Clone, Copy)]
enum Kind {
    /// `0600`, one name: what the agent CLI writes.
    Private,
    /// `0644`, one name.
    Readable,
    /// `0600`, with a second hard link in the same folder.
    TwoNames,
}

/// Renames a new file of `text` over `path`, as the agent CLI does, left as
/// `kind` says. Returns its inode.
fn write_as(path: &Path, text: &str, kind: Kind) -> u64 {
    let tmp = path.with_file_name(".credentials.json.tmp.7");
    fs::write(&tmp, text).unwrap();
    let m = match kind {
        Kind::Readable => 0o644,
        Kind::Private | Kind::TwoNames => 0o600,
    };
    fs::set_permissions(&tmp, fs::Permissions::from_mode(m)).unwrap();
    fs::rename(&tmp, path).unwrap();
    if let Kind::TwoNames = kind {
        fs::hard_link(path, path.with_file_name("elsewhere.json")).unwrap();
    }
    ino_at(path).unwrap()
}

/// The fallback's login with a marker, so it is a newer file of the same
/// account.
fn renewed(text: &str, marker: &str) -> String {
    let mut doc: serde_json::Value = serde_json::from_str(text).unwrap();
    doc["renewed"] = marker.into();
    doc.to_string()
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
    for dir in [
        e.home.join(".claude"),
        e.root.join("spare"),
        e.root.join("work"),
    ] {
        for lock in [LOCK, STORAGE_LOCK] {
            assert!(!dir.join(lock).exists(), "{lock} left in {}", dir.display());
        }
    }
}

fn not_put_back(kind: Kind) {
    let e = env();
    link_in(&e);
    let text = renewed(&fs::read_to_string(e.live()).unwrap(), "profile");
    let file = write_as(&e.slot("spare"), &text, kind);
    let before = (mode(&e.slot("spare")), nlink(&e.slot("spare")));
    assert_eq!(put_back(&e), Outcome::NotActed(not_movable_line("spare")));
    assert_eq!(ino_at(&e.live()), Some(e.t), "the host keeps its login");
    assert_eq!(mode(&e.live()), 0o600);
    assert_eq!(nlink(&e.live()), 1);
    assert_eq!(ino_at(&e.slot("spare")), Some(file), "the file stays");
    assert_eq!((mode(&e.slot("spare")), nlink(&e.slot("spare"))), before);
    assert_eq!(credit_link::load(&e.rs).unwrap().unwrap().at(), At::Plain);
    assert!(!e.rs.journal.exists());
    no_locks_left(&e);
}

#[test]
fn a_readable_file_at_the_profile_path_is_not_put_back() {
    not_put_back(Kind::Readable);
}

#[test]
fn a_file_with_a_second_name_at_the_profile_path_is_not_put_back() {
    not_put_back(Kind::TwoNames);
}

/// The control: a private file with one name is put back, and the host file
/// keeps its mode and has one name.
#[test]
fn a_private_file_with_one_name_is_put_back() {
    let e = env();
    link_in(&e);
    let text = renewed(&fs::read_to_string(e.live()).unwrap(), "profile");
    let file = write_as(&e.slot("spare"), &text, Kind::Private);
    assert!(matches!(put_back(&e), Outcome::PutBack(_)));
    assert_eq!(ino_at(&e.live()), Some(file));
    assert_eq!(mode(&e.live()), 0o600);
    assert_eq!(nlink(&e.live()), 1);
    assert!(is_link(&e.slot("spare")));
    no_locks_left(&e);
}

/// Runs the move in with a writer that ignores the locks and renames a
/// file of `kind` over the profile's path after the host step.
fn move_in_with_write(e: &Env, kind: Kind) -> (Result<(), String>, PathBuf) {
    let p = e.slot("spare");
    let text = renewed(&fs::read_to_string(&p).unwrap(), "unlocked");
    let at = p.clone();
    AFTER_HOST_STEP.with(|h| {
        *h.borrow_mut() = Some(Box::new(move || {
            write_as(&at, &text, kind);
        }));
    });
    let out = swap(
        &e.store,
        &e.rs,
        &e.home,
        Source::Profile(n("work")),
        &n("spare"),
        NOW,
    );
    AFTER_HOST_STEP.with(|h| h.borrow_mut().take());
    (out.map(|_| ()).map_err(|e| e.to_string()), p)
}

fn move_in_stops(kind: Kind) {
    let e = env();
    let (out, p) = move_in_with_write(&e, kind);
    let err = out.expect_err("the move in stops");
    assert!(err.contains(LOGIN_NOT_MOVABLE), "{err}");
    let file = ino_at(&p).unwrap();
    assert_ne!(file, e.t);
    assert!(!is_link(&p), "no link over the newer file");
    assert_eq!(
        ino_at(&e.live()),
        Some(e.t),
        "the host keeps the incoming login"
    );
    assert_ne!(
        ino_at(&e.live()),
        Some(file),
        "the file did not reach the host"
    );
    assert!(e.rs.journal.exists(), "stopped as moved: the journal stays");
}

#[test]
fn a_readable_file_written_during_a_move_in_stops_it_as_moved() {
    move_in_stops(Kind::Readable);
}

#[test]
fn a_file_with_a_second_name_written_during_a_move_in_stops_it_as_moved() {
    move_in_stops(Kind::TwoNames);
}
