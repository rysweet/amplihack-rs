//! Issue #3988, widened outcome: no cycle skips a plan login, or stops a
//! move onto it, because a session runs on its folder. The cycle moves onto
//! the plan login `spare` with a stand-in session in its folder, leaves the
//! recorded link there, and the session's path keeps reaching the same file
//! by inode and content. With the process table unreadable the cycle still
//! moves. A later move away gives `spare` its file back in its folder.
//!
//! Built on the stand-in `/proc` of `tests_issue_3495_cycle` and the fleet
//! of `tests_issue_2910_fixture`. Nothing reads the real `/proc`, the real
//! profile root or any login of this host.

use super::*;
use crate::commands::profile::auto_switch::kit::{FakeExchange, Liveness};
use crate::commands::profile::rotate::cycle::{CycleOutcome, Mode};
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::{
    clock, reporter, run_tuned, set_clock,
};
use crate::commands::profile::rotate::decide::{Probed, Reading, Win, Windows};
use std::os::unix::fs::MetadataExt;

const CREDS: &str = ".credentials.json";

fn reading(full: bool) -> Probed {
    let session = if full { 100.0 } else { 10.0 };
    let reset = Some(clock() + 86_400);
    Probed {
        reading: if full {
            Reading::Exhausted {
                session: Some(session),
                week: Some(30.0),
            }
        } else {
            Reading::Measured {
                session,
                week: 30.0,
            }
        },
        windows: Windows {
            session: Some(Win {
                used: session,
                resets_at: reset,
            }),
            week: Some(Win {
                used: 30.0,
                resets_at: reset,
            }),
            ..Windows::default()
        },
        ..Probed::platform()
    }
}

/// The inode a reader of `p` reaches, following a link as the agent CLI does.
fn reads(p: &Path) -> Option<u64> {
    fs::metadata(p).ok().map(|m| m.ino())
}

fn is_link(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink())
}

fn slot(f: &Fleet, who: &str) -> PathBuf {
    f.e.root.join(who).join(CREDS)
}

/// One watch cycle: the live login is spent, each name in `room` has room
/// and each name in `full` is spent. The host can make a link, and the
/// sessions are read through `scan`.
fn cycle(f: &Fleet, room: &[&str], full: &[&str], scan: fn(&Path) -> Liveness) -> CycleOutcome {
    let table: Vec<(&str, Probed)> = room
        .iter()
        .map(|w| (*w, reading(false)))
        .chain(full.iter().map(|w| (*w, reading(true))))
        .collect();
    run_tuned(
        f,
        reporter(),
        reading(true),
        &table,
        &[],
        Mode::Watch,
        &|ctx| {
            ctx.scan = scan;
            ctx.exchange = FakeExchange::working();
        },
    )
}

fn unreadable(_: &Path) -> Liveness {
    Liveness::Unsupported
}

#[test]
fn the_cycle_moves_onto_a_plan_login_with_a_session_and_leaves_the_link() {
    let f = fleet(&[], &[]);
    let t = Table::new();
    t.process(&f, PID, "claude", &["claude", "--resume"], "spare");
    let _proc = override_proc_root(&t.root);
    let path = slot(&f, "spare");
    let before = (reads(&path), fs::read(&path).unwrap());

    assert_eq!(
        cycle(&f, &["spare"], &[], scan_system),
        CycleOutcome::Swapped,
        "{}",
        f.log()
    );
    let log = f.log();
    assert!(f.live_is("spare"), "{log}");
    assert!(is_link(&path), "spare's folder holds the link: {log}");
    assert!(
        crate::commands::profile::rotate::identify::credit_linked(&f.e.store, &name("spare")),
        "the link is the recorded one: {log}"
    );
    assert_eq!(
        (reads(&path), fs::read(&path).unwrap()),
        before,
        "the session's path reaches the same file by inode and content"
    );
    assert!(!log.contains("session running"), "{log}");
    assert!(!log.contains("skip: spare"), "{log}");
}

#[test]
fn with_the_process_table_unreadable_the_cycle_still_moves() {
    let f = fleet(&[], &[]);
    let path = slot(&f, "spare");
    let before = reads(&path);

    assert_eq!(
        cycle(&f, &["spare"], &[], unreadable),
        CycleOutcome::Swapped,
        "{}",
        f.log()
    );
    let log = f.log();
    assert!(f.live_is("spare"), "{log}");
    assert!(is_link(&path), "{log}");
    assert_eq!(reads(&path), before, "{log}");
    assert!(
        !log.contains(crate::commands::profile::rotate::log::msg::NO_LIVENESS),
        "{log}"
    );
}

#[test]
fn the_move_away_gives_the_plan_login_its_file_back_in_its_folder() {
    let f = fleet(&["other"], &[]);
    let t = Table::new();
    t.process(&f, PID, "claude", &["claude", "--resume"], "spare");
    let _proc = override_proc_root(&t.root);
    assert_eq!(
        cycle(&f, &["spare"], &["other"], scan_system),
        CycleOutcome::Swapped,
        "{}",
        f.log()
    );
    assert!(f.live_is("spare"), "{}", f.log());
    let path = slot(&f, "spare");
    let spare = f.inodes["spare"];

    set_clock(clock() + 7_200);
    assert_eq!(
        cycle(&f, &["other"], &["work"], scan_system),
        CycleOutcome::Swapped,
        "{}",
        f.log()
    );
    let log = f.log();
    assert!(f.live_is("other"), "{log}");
    assert!(!is_link(&path), "the link is gone: {log}");
    assert_eq!(
        fs::symlink_metadata(&path).map(|m| m.ino()).ok(),
        Some(spare),
        "spare's own file is back in its folder: {log}"
    );
    assert_eq!(reads(&path), Some(spare), "the session reads it: {log}");
    assert!(
        !crate::commands::profile::rotate::identify::credit_linked(&f.e.store, &name("spare")),
        "{log}"
    );
}
