//! `rotate::swap` refusals: every check runs before anything is written, so
//! a refused swap leaves the logins, the locks and the journal as they were
//! (D9, issue #1592). Uses the fixture in `tests_swap.rs`.

use super::ledger::Phase;
use super::swap::{Source, swap, swap_by};
use super::tests_swap::{LOCK, NOW, env, ino, ino_at, login, n};
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::euid;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

fn refused<T: std::fmt::Debug>(r: Result<T, ProfileError>) {
    assert!(matches!(r, Err(ProfileError::RotateRefused(_))), "{r:?}");
}

/// Issue #2935, the first macOS refusal at the swap. Where the atomic
/// exchange is absent (every system but Linux), the swap declines with the
/// documented reason before it writes anything: the exchange is never asked,
/// no login moves, no lock is taken and no journal is left.
#[test]
fn a_swap_is_declined_where_the_exchange_is_absent_and_nothing_is_written() {
    use crate::commands::profile::auto_switch::kit::FakeExchange;
    let e = env();
    let absent = FakeExchange::absent();
    let got = swap_by(
        absent.as_ref(),
        &e.store,
        &e.rs,
        &e.home,
        Source::Profile(n("work")),
        &n("spare"),
        NOW,
    );
    match got {
        Err(ProfileError::RotateRefused(reason)) => {
            assert_eq!(reason, "atomic exchange is not supported here");
        }
        other => panic!("expected the documented refusal, got {other:?}"),
    }
    assert!(absent.calls().is_empty(), "declined before the exchange");
    e.assert_unchanged();
    assert!(!e.rs.journal.exists());

    // The same fixture with an exchange that works does swap, so the
    // refusal above came from the exchange and nothing else.
    let working = FakeExchange::working();
    let from = swap_by(
        working.as_ref(),
        &e.store,
        &e.rs,
        &e.home,
        Source::Profile(n("work")),
        &n("spare"),
        NOW,
    )
    .unwrap();
    assert_eq!(from, n("work"));
    // Issue #3988: the move itself is the link route, which uses no
    // exchange; the check above still declines a host without one.
    assert!(working.calls().is_empty());
    assert_eq!(ino_at(&e.live()), Some(e.t));
    assert_eq!(ino_at(&e.slot("work")), Some(e.l));
    assert!(e.linked("spare"));
}

#[test]
fn a_swap_is_refused_when_the_source_already_has_a_login() {
    let e = env();
    let s = login(&e.slot("work"));
    refused(e.swap());
    assert_eq!(ino_at(&e.slot("work")), Some(s));
    assert_eq!(ino_at(&e.live()), Some(e.l));
    assert_eq!(ino_at(&e.slot("spare")), Some(e.t));
    assert!(!e.rs.journal.exists());
}

#[test]
fn a_swap_is_refused_for_a_loosened_hard_linked_or_missing_target() {
    let e = env();
    fs::set_permissions(e.slot("spare"), fs::Permissions::from_mode(0o644)).unwrap();
    refused(e.swap());
    e.assert_unchanged();
    fs::set_permissions(e.slot("spare"), fs::Permissions::from_mode(0o600)).unwrap();
    fs::hard_link(e.slot("spare"), e.root.join("spare/extra-link")).unwrap();
    refused(e.swap());
    e.assert_unchanged();
    fs::remove_file(e.root.join("spare/extra-link")).unwrap();
    fs::rename(e.slot("spare"), e.root.join("spare/aside")).unwrap();
    refused(e.swap());
    assert_eq!(ino_at(&e.live()), Some(e.l));
}

#[test]
fn a_swap_is_refused_for_an_unsafe_home() {
    let e = env();
    fs::set_permissions(e.home.join(".claude"), fs::Permissions::from_mode(0o777)).unwrap();
    refused(e.swap());
    fs::set_permissions(e.home.join(".claude"), fs::Permissions::from_mode(0o700)).unwrap();
    e.assert_unchanged();

    let link = e.home.with_file_name("home-link");
    std::os::unix::fs::symlink(&e.home, &link).unwrap();
    refused(swap(
        &e.store,
        &e.rs,
        &link,
        Source::Profile(n("work")),
        &n("spare"),
        NOW,
    ));
    refused(swap(
        &e.store,
        &e.rs,
        Path::new("relative/home"),
        Source::Profile(n("work")),
        &n("spare"),
        NOW,
    ));
    e.assert_unchanged();
}

#[test]
fn a_swap_is_refused_for_a_profile_root_others_can_write() {
    let e = env();
    fs::set_permissions(&e.root, fs::Permissions::from_mode(0o777)).unwrap();
    refused(e.swap());
    fs::set_permissions(&e.root, fs::Permissions::from_mode(0o700)).unwrap();
    e.assert_unchanged();
}

#[test]
fn a_swap_is_refused_while_a_journal_is_pending() {
    let e = env();
    e.rs.save_journal(&e.journal(Phase::Inconsistent)).unwrap();
    assert!(e.swap().is_err());
    assert_eq!(ino_at(&e.live()), Some(e.l));
    assert_eq!(ino_at(&e.slot("spare")), Some(e.t));
}

#[test]
fn a_refresh_lock_held_in_the_target_refuses_the_swap_and_is_left_in_place() {
    let e = env();
    fs::create_dir(e.root.join("spare").join(LOCK)).unwrap();
    let foreign = ino(&e.root.join("spare").join(LOCK));
    refused(e.swap());
    e.assert_unchanged();
    assert_eq!(ino_at(&e.root.join("spare").join(LOCK)), Some(foreign));
    assert!(!e.home.join(".claude").join(LOCK).exists(), "no lock taken");
}

#[test]
fn a_refresh_lock_held_by_the_live_session_refuses_the_swap() {
    // A refresh during the exchange would write the outgoing token over
    // the incoming login, so the swap waits for the next cycle.
    let e = env();
    let lock = e.home.join(".claude").join(LOCK);
    fs::create_dir(&lock).unwrap();
    let foreign = ino(&lock);
    refused(e.swap());
    e.assert_unchanged();
    assert_eq!(
        ino_at(&lock),
        Some(foreign),
        "Claude's lock is never broken"
    );
    assert!(!e.root.join("spare").join(LOCK).exists(), "no lock taken");
}

#[cfg(target_os = "linux")]
#[test]
fn a_refused_adopting_swap_leaves_no_empty_profile() {
    let e = env();
    fs::create_dir(e.home.join(".claude").join(LOCK)).unwrap();
    refused(swap(
        &e.store,
        &e.rs,
        &e.home,
        Source::Adopt,
        &n("spare"),
        NOW,
    ));
    e.assert_unchanged();
    assert!(!e.root.join("default-original").exists());
}

#[cfg(target_os = "linux")]
#[test]
fn a_failed_move_to_the_source_releases_the_locks() {
    let e = env();
    // The source profile cannot be written. Issue #3988: the move in gives
    // the outgoing login its second name there first, so the swap stops
    // before any login moved and takes back what it wrote.
    fs::set_permissions(e.root.join("work"), fs::Permissions::from_mode(0o500)).unwrap();
    let r = e.swap();
    fs::set_permissions(e.root.join("work"), fs::Permissions::from_mode(0o700)).unwrap();
    if euid() == 0 {
        return; // root ignores the directory's mode, so the move succeeds.
    }
    assert!(matches!(r, Err(ProfileError::RotateRefused(_))), "{r:?}");
    assert!(
        !e.home.join(".claude").join(LOCK).exists(),
        "home lock released"
    );
    assert!(
        !e.root.join("spare").join(LOCK).exists(),
        "target lock released"
    );
    e.assert_unchanged();
}

#[test]
fn a_swap_is_refused_when_home_claude_json_is_not_an_object() {
    // `s3` could not record the new account, so nothing may move.
    let e = env();
    let cj = e.home.join(".claude.json");
    fs::write(&cj, "[1, 2]").unwrap();
    refused(e.swap());
    assert_eq!(ino_at(&e.live()), Some(e.l));
    assert_eq!(ino_at(&e.slot("spare")), Some(e.t));
    assert!(!e.rs.journal.exists());
    assert!(!e.home.join(".claude").join(LOCK).exists(), "no lock taken");
    assert_eq!(fs::read_to_string(&cj).unwrap(), "[1, 2]", "left as found");
}

/// Issue #4137: a login that comes to `~/.claude` after the switch found
/// none there stays, and the profile keeps its own.
#[test]
fn a_login_that_appeared_in_an_empty_home_is_not_replaced() {
    let e = env();
    let got = swap(&e.store, &e.rs, &e.home, Source::Empty, &n("spare"), NOW);
    match got {
        Err(ProfileError::RotateRefused(reason)) => {
            assert!(reason.contains("a login appeared in ~/.claude"), "{reason}");
        }
        other => panic!("expected a refusal, got {other:?}"),
    }
    e.assert_unchanged();
    assert!(!e.root.join("spare").join(LOCK).exists(), "no lock is left");
}
