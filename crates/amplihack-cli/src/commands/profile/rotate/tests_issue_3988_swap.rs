//! Issue #3988: the credit link's move in and move away, through the
//! journalled swap. Shares the fixture in `tests_swap.rs`: `work` is live
//! with login `l` at the host path, `spare` (the credit fallback, with a
//! session on its folder) holds login `t`. Every assertion about a login is
//! by inode, and each reader is checked by what it reads through its path.

use super::credit_link::{self, At, IN_TMP, OUT_TMP, RECORD, STORAGE_LOCK};
use crate::commands::profile::rotate::ledger::{LinkJournal, LinkKind, Phase, RotateJournal};
use crate::commands::profile::rotate::swap::{RecoverOutcome, Source, swap};
use crate::commands::profile::rotate::tests_swap::{Env, LOCK, NOW, env, ino_at, n};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

/// The inode a reader of `p` reaches, following links as the agent CLI does.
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

fn record(e: &Env) -> Option<credit_link::Record> {
    credit_link::load(&e.rs).unwrap()
}

fn no_locks_left(e: &Env) {
    for dir in [
        e.home.join(".claude"),
        e.root.join("spare"),
        e.root.join("work"),
    ] {
        for lock in [LOCK, STORAGE_LOCK] {
            assert!(
                !dir.join(lock).exists(),
                "{} left in {}",
                lock,
                dir.display()
            );
        }
    }
}

#[test]
fn move_in_puts_the_credit_login_at_the_host_and_a_link_in_its_folder() {
    let e = env();
    link_in(&e);
    // The host path holds the credit login itself, not a link.
    assert!(!is_link(&e.live()));
    assert_eq!(ino_at(&e.live()), Some(e.t));
    // The fallback's folder holds a link to the host path, read as the same file.
    assert!(is_link(&e.slot("spare")));
    assert_eq!(fs::read_link(e.slot("spare")).unwrap(), e.live());
    assert_eq!(reads(&e.slot("spare")), Some(e.t));
    // The plan login went to its own folder, by rename, with one name.
    assert_eq!(ino_at(&e.slot("work")), Some(e.l));
    assert_eq!(fs::metadata(e.slot("work")).unwrap().nlink(), 1);
    assert_eq!(
        fs::metadata(e.live()).unwrap().nlink(),
        1,
        "no copy, no spare name"
    );
    let r = record(&e).expect("the link is recorded");
    assert_eq!(r.profile, "spare");
    assert_eq!(r.at(), At::Standing);
    assert!(!e.rs.journal.exists());
    assert!(!e.home.join(".claude").join(IN_TMP).exists());
    no_locks_left(&e);
    assert_eq!(
        e.rs.load_ledger().unwrap().unwrap().live.as_deref(),
        Some("spare")
    );
}

#[test]
fn readers_treat_only_the_recorded_link_as_no_login_of_its_own() {
    let e = env();
    link_in(&e);
    assert!(credit_link::linked(&e.slot("spare")));
    // Test (h): a link the rotator did not make is not followed.
    let other = e.root.join("work").join("elsewhere.json");
    fs::write(&other, "{}").unwrap();
    let work_slot = e.slot("work");
    fs::remove_file(&work_slot).unwrap();
    std::os::unix::fs::symlink(&other, &work_slot).unwrap();
    assert!(!credit_link::linked(&work_slot));
    // A link at the recorded path with another target is not the rotator's.
    fs::remove_file(e.slot("spare")).unwrap();
    std::os::unix::fs::symlink(&other, e.slot("spare")).unwrap();
    assert!(!credit_link::linked(&e.slot("spare")));
    assert_eq!(record(&e).unwrap().at(), At::Other);
}

#[test]
fn a_renewal_by_rename_on_the_host_side_reaches_the_folder_through_the_link() {
    let e = env();
    link_in(&e);
    let tmp = e.home.join(".claude").join(".credentials.json.tmp.1");
    fs::write(&tmp, "{\"claudeAiOauth\":{\"accessToken\":\"renewed\"}}").unwrap();
    fs::rename(&tmp, e.live()).unwrap();
    let renewed = ino_at(&e.live()).unwrap();
    assert_ne!(renewed, e.t);
    assert_eq!(
        reads(&e.slot("spare")),
        Some(renewed),
        "the link still resolves"
    );
    assert!(
        fs::read_to_string(e.slot("spare"))
            .unwrap()
            .contains("renewed")
    );
    assert_eq!(record(&e).unwrap().at(), At::Standing);
}

#[test]
fn a_renewal_by_rename_on_the_profile_side_replaces_the_link_with_the_renewed_file() {
    let e = env();
    link_in(&e);
    let tmp = e.root.join("spare").join(".credentials.json.tmp.2");
    fs::write(&tmp, "{\"claudeAiOauth\":{\"accessToken\":\"renewed\"}}").unwrap();
    fs::rename(&tmp, e.slot("spare")).unwrap();
    // The session on the folder reads its renewed login; the host keeps the
    // older file until the put back.
    assert!(!is_link(&e.slot("spare")));
    assert!(
        fs::read_to_string(e.slot("spare"))
            .unwrap()
            .contains("renewed")
    );
    assert_eq!(ino_at(&e.live()), Some(e.t));
    assert_eq!(record(&e).unwrap().at(), At::Plain);
    assert!(!credit_link::linked(&e.slot("spare")));
}

#[test]
fn an_in_place_write_through_the_link_changes_the_host_file() {
    let e = env();
    link_in(&e);
    fs::write(
        e.slot("spare"),
        "{\"claudeAiOauth\":{\"accessToken\":\"in-place\"}}",
    )
    .unwrap();
    assert!(is_link(&e.slot("spare")));
    assert_eq!(ino_at(&e.live()), Some(e.t));
    assert!(fs::read_to_string(e.live()).unwrap().contains("in-place"));
    assert_eq!(record(&e).unwrap().at(), At::Standing);
}

#[test]
fn move_away_gives_the_credit_login_back_to_its_folder() {
    let e = env();
    link_in(&e);
    let out = swap(
        &e.store,
        &e.rs,
        &e.home,
        Source::Profile(n("spare")),
        &n("work"),
        NOW + 60,
    );
    assert_eq!(out.unwrap(), n("spare"));
    assert_eq!(
        ino_at(&e.live()),
        Some(e.l),
        "the host reads the plan login"
    );
    assert!(!is_link(&e.slot("spare")));
    assert_eq!(
        ino_at(&e.slot("spare")),
        Some(e.t),
        "the folder holds the credit login"
    );
    assert_eq!(fs::metadata(e.slot("spare")).unwrap().nlink(), 1);
    // Widened: the move away is a move in for the incoming login, which
    // leaves its own link and record.
    assert!(
        is_link(&e.slot("work")),
        "the incoming folder holds the link"
    );
    let rec = record(&e).expect("the record names the incoming login");
    assert_eq!((rec.profile.as_str(), rec.at()), ("work", At::Standing));
    assert!(!e.root.join("spare").join(OUT_TMP).exists());
    assert!(!e.rs.journal.exists());
    no_locks_left(&e);
    assert_eq!(
        e.rs.load_ledger().unwrap().unwrap().live.as_deref(),
        Some("work")
    );
}

#[test]
fn move_away_after_a_profile_side_write_is_refused_and_moves_nothing() {
    let e = env();
    link_in(&e);
    let tmp = e.root.join("spare").join(".credentials.json.tmp.3");
    fs::write(&tmp, "{}").unwrap();
    fs::rename(&tmp, e.slot("spare")).unwrap();
    let plain = ino_at(&e.slot("spare"));
    let out = swap(
        &e.store,
        &e.rs,
        &e.home,
        Source::Profile(n("spare")),
        &n("work"),
        NOW + 60,
    );
    assert!(out.is_err());
    assert_eq!(ino_at(&e.live()), Some(e.t));
    assert_eq!(ino_at(&e.slot("spare")), plain);
    assert_eq!(ino_at(&e.slot("work")), Some(e.l));
    assert!(!e.rs.journal.exists());
    no_locks_left(&e);
}

#[test]
fn a_held_storage_lock_in_the_folder_refuses_the_move_in() {
    let e = env();
    fs::create_dir(e.root.join("spare").join(STORAGE_LOCK)).unwrap();
    let out = swap(
        &e.store,
        &e.rs,
        &e.home,
        Source::Profile(n("work")),
        &n("spare"),
        NOW,
    );
    assert!(out.is_err());
    e.assert_unchanged();
    assert!(
        e.root.join("spare").join(STORAGE_LOCK).exists(),
        "not ours to remove"
    );
    assert!(!e.home.join(".claude").join(STORAGE_LOCK).exists());
}

fn link_journal(
    e: &Env,
    kind: LinkKind,
    from: &str,
    to: &str,
    live: u64,
    target: u64,
) -> RotateJournal {
    let mut identity = e.journal(Phase::J0).identity;
    if from == "spare" {
        // The step goes the other way: so do the identities it authorized.
        identity = identity.map(|mut i| {
            std::mem::swap(&mut i.outgoing, &mut i.incoming);
            i
        });
    }
    RotateJournal {
        from: from.into(),
        to: to.into(),
        live_ino: live,
        target_ino: target,
        identity,
        link: Some(LinkJournal {
            kind,
            profile: "spare".into(),
            locks: Vec::new(),
        }),
        ..e.journal(Phase::J0)
    }
}

/// Test (f), in the library: a move in stopped after the plan login got
/// its second name and before the host step rolls back.
#[test]
fn a_move_in_stopped_after_the_second_name_rolls_back() {
    let e = env();
    fs::hard_link(e.live(), e.slot("work")).unwrap();
    e.rs.save_journal(&link_journal(&e, LinkKind::In, "work", "spare", e.l, e.t))
        .unwrap();
    assert_eq!(
        e.recover().unwrap(),
        RecoverOutcome::RolledBack {
            from: n("work"),
            to: n("spare")
        }
    );
    e.assert_unchanged();
    assert_eq!(fs::metadata(e.live()).unwrap().nlink(), 1);
    assert!(record(&e).is_none());
}

/// A move in stopped after the host step and before the link goes forward:
/// the link is made and the swap finishes.
#[test]
fn a_move_in_stopped_after_the_host_step_finishes_forward() {
    let e = env();
    fs::hard_link(e.live(), e.slot("work")).unwrap();
    let tmp = e.home.join(".claude").join(IN_TMP);
    fs::hard_link(e.slot("spare"), &tmp).unwrap();
    fs::rename(&tmp, e.live()).unwrap();
    e.rs.save_journal(&link_journal(&e, LinkKind::In, "work", "spare", e.l, e.t))
        .unwrap();
    assert_eq!(
        e.recover().unwrap(),
        RecoverOutcome::RolledForward {
            from: n("work"),
            to: n("spare")
        }
    );
    assert_eq!(ino_at(&e.live()), Some(e.t));
    assert!(is_link(&e.slot("spare")));
    assert_eq!(reads(&e.slot("spare")), Some(e.t));
    assert_eq!(ino_at(&e.slot("work")), Some(e.l));
    assert_eq!(record(&e).unwrap().at(), At::Standing);
    assert!(!e.rs.journal.exists());
}

/// A move away stopped after the credit login got its name back in its
/// folder and before the host step: the link is made again.
#[test]
fn a_move_away_stopped_before_the_host_step_keeps_the_link() {
    let e = env();
    link_in(&e);
    let out = e.root.join("spare").join(OUT_TMP);
    fs::hard_link(e.live(), &out).unwrap();
    fs::rename(&out, e.slot("spare")).unwrap();
    e.rs.save_journal(&link_journal(&e, LinkKind::Out, "spare", "work", e.t, e.l))
        .unwrap();
    assert_eq!(
        e.recover().unwrap(),
        RecoverOutcome::RolledBack {
            from: n("spare"),
            to: n("work")
        }
    );
    assert_eq!(ino_at(&e.live()), Some(e.t));
    assert!(is_link(&e.slot("spare")));
    assert_eq!(reads(&e.slot("spare")), Some(e.t));
    assert_eq!(ino_at(&e.slot("work")), Some(e.l));
    assert_eq!(record(&e).unwrap().at(), At::Standing);
}

/// A move away stopped after the host step finishes forward and clears
/// the record.
#[test]
fn a_move_away_stopped_after_the_host_step_finishes_forward() {
    let e = env();
    link_in(&e);
    let out = e.root.join("spare").join(OUT_TMP);
    fs::hard_link(e.live(), &out).unwrap();
    fs::rename(&out, e.slot("spare")).unwrap();
    fs::rename(e.slot("work"), e.live()).unwrap();
    e.rs.save_journal(&link_journal(&e, LinkKind::Out, "spare", "work", e.t, e.l))
        .unwrap();
    assert_eq!(
        e.recover().unwrap(),
        RecoverOutcome::RolledForward {
            from: n("spare"),
            to: n("work")
        }
    );
    assert_eq!(ino_at(&e.live()), Some(e.l));
    assert_eq!(ino_at(&e.slot("spare")), Some(e.t));
    assert!(!is_link(&e.slot("spare")));
    assert!(record(&e).is_none());
    assert!(!e.rs.dir.join(RECORD).exists());
}

/// A journal from before this change, with no link fields, reads unchanged.
#[test]
fn an_older_journal_without_link_fields_reads_unchanged() {
    let e = env();
    let mut v = serde_json::to_value(e.journal(Phase::J0)).unwrap();
    assert!(v.get("link").is_none(), "absent fields are not written");
    v.as_object_mut().unwrap().remove("link");
    let j: RotateJournal = serde_json::from_value(v).unwrap();
    assert!(j.link.is_none());
}
