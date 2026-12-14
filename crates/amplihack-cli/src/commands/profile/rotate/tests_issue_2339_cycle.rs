//! Issue #2339: the watch loop's wiring, [`Follow::cycle_start`], with the
//! in-flight check and the exec injected, and [`claims_start`], the
//! continuation branch at the top of `watch` (I10). Uses the fake host of
//! `tests_issue_2339.rs`.

use super::super::ledger::RotateState;
use super::super::self_record;
use super::tests::{Host, PID};
use super::{BinaryLine, Follow, claims_start};
use std::cell::RefCell;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

type Calls = RefCell<Vec<(PathBuf, Vec<OsString>)>>;

fn argv() -> Vec<OsString> {
    ["amplihack", "profile", "rotate", "watch", "--spawned"]
        .map(OsString::from)
        .into()
}

fn follow(h: &Host) -> Follow {
    Follow::new(h.tracked(), h.proc_root.clone(), argv(), PID)
}

/// One cycle start whose exec records its call and fails.
fn cycle(f: &mut Follow, h: &Host, quiet: bool, stop: &AtomicBool, calls: &Calls) {
    f.cycle_start(
        || quiet,
        stop,
        &h.rs,
        |target: &Path, argv: &[OsString]| {
            calls
                .borrow_mut()
                .push((target.to_path_buf(), argv.to_vec()));
            std::io::Error::from_raw_os_error(libc::ETXTBSY)
        },
    );
}

/// The number of lines in the rotate log. The tests count lines and do
/// not read their text.
fn lines(h: &Host) -> usize {
    fs::read_to_string(&h.rs.log).map_or(0, |t| t.lines().count())
}

#[test]
fn an_unchanged_binary_neither_logs_nor_executes() {
    let h = Host::new();
    let (mut f, calls) = (follow(&h), Calls::default());
    cycle(&mut f, &h, true, &AtomicBool::new(false), &calls);
    assert!(calls.borrow().is_empty());
    assert_eq!(lines(&h), 0);
}

#[test]
fn an_unusable_installed_binary_is_logged_once_and_never_executed() {
    let h = Host::new();
    let (mut f, calls) = (follow(&h), Calls::default());
    h.install(0o644);
    for _ in 0..3 {
        cycle(&mut f, &h, true, &AtomicBool::new(false), &calls);
    }
    assert!(calls.borrow().is_empty());
    assert_eq!(lines(&h), 1, "logged once");
    assert_eq!(f.tracked(), Some(h.link().as_path()), "still following");
}

#[test]
fn reads_in_flight_are_logged_once_and_the_exec_waits() {
    let h = Host::new();
    let (mut f, calls) = (follow(&h), Calls::default());
    h.install(0o755);
    let stop = AtomicBool::new(false);
    cycle(&mut f, &h, false, &stop, &calls);
    cycle(&mut f, &h, false, &stop, &calls);
    assert!(calls.borrow().is_empty());
    assert_eq!(lines(&h), 1, "logged once");
    cycle(&mut f, &h, true, &stop, &calls);
    assert_eq!(calls.borrow().len(), 1);
}

/// I7: a stop that lands after the decision, here while the in-flight
/// check runs, is seen by the final check and nothing is executed.
#[test]
fn a_stop_after_the_decision_is_seen_by_the_final_check() {
    let h = Host::new();
    let (mut f, calls) = (follow(&h), Calls::default());
    h.install(0o755);
    let stop = AtomicBool::new(false);
    f.cycle_start(
        || {
            stop.store(true, Ordering::SeqCst);
            true
        },
        &stop,
        &h.rs,
        |_: &Path, _: &[OsString]| panic!("executed after a stop"),
    );
    assert!(calls.borrow().is_empty());
    assert_eq!(f.tracked(), Some(h.link().as_path()), "no failure recorded");
}

/// I3, I5 and I8: the exec runs the tracked link with the same argv; when
/// it fails, the rotator stops following, the follow claim leaves
/// `rotator.json`, so status stops promising a switch, and no later cycle
/// tries again, not even for a later install.
#[test]
fn a_failed_exec_ends_following_and_clears_the_status_claim() {
    let h = Host::new();
    let (mut f, calls) = (follow(&h), Calls::default());
    self_record::write(&h.rs, PID, 5, f.tracked()).unwrap();
    h.install(0o755);
    assert_eq!(h.status(), BinaryLine::Switches(PID));
    let stop = AtomicBool::new(false);
    cycle(&mut f, &h, true, &stop, &calls);
    assert_eq!(*calls.borrow(), vec![(h.link(), argv())]);
    let logged = lines(&h);
    assert_eq!(f.tracked(), None, "no longer following");
    assert!(!self_record::follows_install(&h.rs, PID, &h.link()));
    assert_eq!(h.status(), BinaryLine::Restart(PID));
    assert!(
        self_record::honours_hold(&h.rs, PID),
        "the rest of the record stays"
    );

    for _ in 0..2 {
        cycle(&mut f, &h, true, &stop, &calls);
    }
    h.install_as("three", 0o755);
    cycle(&mut f, &h, true, &stop, &calls);
    assert_eq!(calls.borrow().len(), 1, "no retry");
    assert_eq!(lines(&h), logged, "nothing more is logged");
}

/// I10: only a watch that is not `--spawned` and is not continuing after a
/// re-exec takes the lock, claims the pid file and writes the owner marker.
#[test]
fn a_watch_claims_its_start_unless_spawned_or_continuing() {
    let root = tempfile::tempdir().unwrap();
    let rs = RotateState::new(root.path());
    rs.ensure().unwrap();
    assert!(claims_start(false, &rs), "no pid file");
    assert!(!claims_start(true, &rs), "spawned");
    rs.write("rotate.pid", format!("{PID}\n").as_bytes())
        .unwrap();
    assert!(claims_start(false, &rs), "another rotator's pid");
    rs.write("rotate.pid", format!("{}\n", std::process::id()).as_bytes())
        .unwrap();
    assert!(!claims_start(false, &rs), "continuing after a re-exec");
    assert!(!claims_start(true, &rs));
}
