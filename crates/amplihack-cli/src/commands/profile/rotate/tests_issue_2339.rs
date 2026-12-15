//! Issue #2339: a running rotator follows the installed binary. A fake
//! `/proc` (`self/exe` and `<pid>/exe` as hard links, which keep the inode
//! that ran, as the real links do) and a fake installed binary in a
//! temporary home. Asserts on decisions, records and the `binary:` line.

use super::super::inflight::InFlight;
use super::super::ledger::RotateState;
use super::super::self_record;
use super::{BinaryLine, Step, decide, holds_own_pid, installed_link, status_line, tracked_path};
use amplihack_utils::rotator_status::{DaemonState, daemon_state};
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

/// The fake rotator's pid; never this test process's (a pid file naming
/// the reader's own pid reads as stale).
pub(super) const PID: u32 = 4242;
const WATCH: &[u8] = b"amplihack\0profile\0rotate\0watch\0--spawned\0";

pub(super) fn executable(p: &Path, bytes: &[u8]) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, bytes).unwrap();
    fs::set_permissions(p, fs::Permissions::from_mode(0o755)).unwrap();
}

fn private_dir(p: &Path) {
    fs::create_dir_all(p).unwrap();
    fs::set_permissions(p, fs::Permissions::from_mode(0o700)).unwrap();
}

/// A home whose published link points at a release binary, as install
/// leaves it (issue #1954), a `/proc` whose `self/exe` is that binary, and
/// a rotate root whose pid file names [`PID`], running that binary too.
pub(super) struct Host {
    pub(super) dir: tempfile::TempDir,
    pub(super) home: PathBuf,
    pub(super) release: PathBuf,
    pub(super) proc_root: PathBuf,
    pub(super) rs: RotateState,
}

impl Host {
    pub(super) fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let release = dir.path().join("releases/one/bin/amplihack");
        executable(&release, b"build one");
        fs::create_dir_all(installed_link(&home).parent().unwrap()).unwrap();
        symlink(&release, installed_link(&home)).unwrap();
        let proc_root = dir.path().join("proc");
        fs::create_dir_all(proc_root.join("self")).unwrap();
        fs::hard_link(&release, proc_root.join("self/exe")).unwrap();
        let root = dir.path().join("root");
        private_dir(&root);
        let rs = RotateState::new(&root);
        rs.ensure().unwrap();
        rs.write("rotate.pid", format!("{PID}\n").as_bytes())
            .unwrap();
        let pid_dir = proc_root.join(PID.to_string());
        private_dir(&pid_dir);
        fs::write(pid_dir.join("cmdline"), WATCH).unwrap();
        fs::hard_link(&release, pid_dir.join("exe")).unwrap();
        Self {
            dir,
            home,
            release,
            proc_root,
            rs,
        }
    }

    pub(super) fn link(&self) -> PathBuf {
        installed_link(&self.home)
    }

    pub(super) fn tracked(&self) -> Option<PathBuf> {
        tracked_path(&self.home, &self.own())
    }

    /// Install release `name` and switch the link to it by rename.
    pub(super) fn install_as(&self, name: &str, mode: u32) -> PathBuf {
        let next = self
            .dir
            .path()
            .join("releases")
            .join(name)
            .join("bin/amplihack");
        executable(&next, name.as_bytes());
        fs::set_permissions(&next, fs::Permissions::from_mode(mode)).unwrap();
        let staged = self.link().with_extension("next");
        symlink(&next, &staged).unwrap();
        fs::rename(&staged, self.link()).unwrap();
        next
    }

    pub(super) fn install(&self, mode: u32) -> PathBuf {
        self.install_as("two", mode)
    }

    /// Make both this process's and the rotator's image `other`.
    fn run_from(&self, other: &Path) {
        for exe in [self.own(), self.pid_exe()] {
            fs::remove_file(&exe).unwrap();
            fs::hard_link(other, &exe).unwrap();
        }
    }

    /// The fake `/proc/self/exe`: this process's own image.
    pub(super) fn own(&self) -> PathBuf {
        self.proc_root.join("self/exe")
    }

    fn pid_exe(&self) -> PathBuf {
        self.proc_root.join(PID.to_string()).join("exe")
    }

    fn decide(&self, quiet: bool, stop: bool) -> Step {
        let tracked = self.tracked();
        decide(
            tracked.as_deref(),
            &self.own(),
            || quiet,
            &AtomicBool::new(stop),
        )
    }

    /// The `binary:` line for the state read from the fake `/proc`, as
    /// `status` reads it.
    pub(super) fn status(&self) -> BinaryLine {
        let state = daemon_state(&self.rs.pid, &self.proc_root, None);
        status_line(state, &self.rs, Some(&self.home), &self.proc_root)
    }
}

#[test]
fn the_published_link_is_tracked() {
    let h = Host::new();
    assert_eq!(h.tracked(), Some(h.link()));
}

#[test]
fn without_a_published_link_nothing_is_tracked() {
    let h = Host::new();
    fs::remove_file(h.link()).unwrap();
    assert_eq!(h.tracked(), None);
}

/// `rotate start` spawns the watch with `current_exe()`, so a rotator
/// started from a development build has that build's absolute path as
/// `argv[0]`. It tracks nothing, so a rebuild never re-executes it.
#[test]
fn a_rotator_started_from_a_development_build_tracks_nothing() {
    let h = Host::new();
    let dev = h.dir.path().join("checkout/target/release/amplihack");
    executable(&dev, b"dev build");
    h.run_from(&dev);
    assert_eq!(h.tracked(), None);
    executable(&dev.with_extension("new"), b"dev rebuild");
    fs::rename(dev.with_extension("new"), &dev).unwrap();
    assert_eq!(h.decide(true, false), Step::Stay);
    h.install(0o755);
    assert_eq!(h.decide(true, false), Step::Stay);
}

#[test]
fn the_same_binary_stays() {
    let h = Host::new();
    assert_eq!(h.decide(true, false), Step::Stay);
}

#[test]
fn a_replaced_binary_re_executes_the_tracked_path() {
    let h = Host::new();
    let tracked = h.tracked();
    h.install(0o755);
    let step = decide(
        tracked.as_deref(),
        &h.own(),
        || true,
        &AtomicBool::new(false),
    );
    assert_eq!(step, Step::Reexec(h.link()));
    assert_ne!(step, Step::Reexec(h.proc_root.join("self/exe")));
}

#[test]
fn a_plain_file_replaced_by_rename_re_executes() {
    let h = Host::new();
    fs::remove_file(h.link()).unwrap();
    let file = h.link();
    fs::hard_link(&h.release, &file).unwrap();
    let tracked = h.tracked();
    assert_eq!(tracked, Some(file.clone()));
    let staged = file.with_extension("new");
    executable(&staged, b"build two");
    fs::rename(&staged, &file).unwrap();
    let step = decide(
        tracked.as_deref(),
        &h.own(),
        || true,
        &AtomicBool::new(false),
    );
    assert_eq!(step, Step::Reexec(file));
}

#[test]
fn a_missing_or_unexecutable_installed_binary_does_not_re_execute() {
    let h = Host::new();
    let tracked = h.tracked();
    let at = || {
        decide(
            tracked.as_deref(),
            &h.own(),
            || true,
            &AtomicBool::new(false),
        )
    };
    h.install(0o644);
    assert_eq!(at(), Step::Unusable);
    fs::remove_file(h.link()).unwrap();
    assert_eq!(at(), Step::Unusable);
}

/// I5: an installed binary other users can write is not used. Group
/// write follows the state files' rule, which allows the user's private
/// group, so it is not asserted here.
#[test]
fn an_installed_binary_others_can_write_does_not_re_execute() {
    let h = Host::new();
    let tracked = h.tracked();
    assert!(tracked.is_some());
    let at = || {
        decide(
            tracked.as_deref(),
            &h.own(),
            || true,
            &AtomicBool::new(false),
        )
    };
    h.install(0o757);
    assert_eq!(at(), Step::Unusable);
    h.install_as("three", 0o755);
    assert_eq!(at(), Step::Reexec(h.link()));
}

#[test]
fn a_set_stop_flag_does_not_re_execute() {
    let h = Host::new();
    h.install(0o755);
    assert_eq!(h.decide(true, true), Step::Stay);
}

#[test]
fn reads_in_flight_defer_the_re_exec() {
    let h = Host::new();
    let tracked = h.tracked();
    h.install(0o755);
    assert_eq!(
        decide(
            tracked.as_deref(),
            &h.own(),
            || false,
            &AtomicBool::new(false)
        ),
        Step::Defer
    );
}

#[test]
fn no_proc_tracks_nothing_and_never_re_executes() {
    let h = Host::new();
    let gone = h.proc_root.join("absent");
    let no_image = gone.join("self/exe");
    assert_eq!(tracked_path(&h.home, &no_image), None);
    h.install(0o755);
    let link = h.link();
    let step = decide(Some(&link), &no_image, || true, &AtomicBool::new(false));
    assert_eq!(step, Step::Stay);
    let state = daemon_state(&h.rs.pid, &gone, None);
    assert_eq!(
        status_line(state, &h.rs, Some(&h.home), &gone),
        BinaryLine::Unknown
    );
}

#[test]
fn in_flight_reads_are_idle_only_once_none_runs() {
    let cancel = Arc::new(AtomicBool::new(false));
    let mut reads: InFlight<u8, u8> = InFlight::with_cancel(Duration::from_secs(60), cancel);
    assert!(reads.idle());
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    reads.start_all(vec![(1, Box::new(move || rx.recv().map_or(0, |()| 7)))], 1);
    assert!(!reads.idle());
    tx.send(()).unwrap();
    let end = Instant::now() + Duration::from_secs(10);
    while !reads.idle() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(reads.idle());
    assert_eq!(reads.collect(), vec![(1, 7)], "the result is kept");
}

/// I9: a read dropped as stale still counts until its thread ends, since
/// it may still refresh a token; its late result is not used.
#[test]
fn a_dropped_read_counts_until_its_thread_ends() {
    let cancel = Arc::new(AtomicBool::new(false));
    let mut reads: InFlight<u8, u8> = InFlight::with_cancel(Duration::ZERO, cancel);
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    reads.start_all(vec![(1, Box::new(move || rx.recv().map_or(0, |()| 7)))], 1);
    let later = || Instant::now() + Duration::from_secs(1);
    let end = Instant::now() + Duration::from_secs(10);
    let mut dropped = Vec::new();
    while dropped.is_empty() && Instant::now() < end {
        dropped = reads.drop_stale(later());
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(dropped, [1], "dropped once working");
    assert!(!reads.busy(&1), "a new read of the key may start");
    assert!(!reads.idle(), "its thread still runs");
    tx.send(()).unwrap();
    while !reads.idle() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(reads.idle());
    assert!(reads.collect().is_empty(), "the late result is not used");
}

#[test]
fn a_pid_file_holding_this_process_is_a_continuation() {
    let root = tempfile::tempdir().unwrap();
    let rs = RotateState::new(root.path());
    rs.ensure().unwrap();
    assert!(!holds_own_pid(&rs));
    rs.write("rotate.pid", format!("{}\n", std::process::id()).as_bytes())
        .unwrap();
    assert!(holds_own_pid(&rs));
    rs.write("rotate.pid", format!("{PID}\n").as_bytes())
        .unwrap();
    assert!(!holds_own_pid(&rs));
}

#[test]
fn the_rotator_records_the_path_it_follows() {
    let h = Host::new();
    let link = h.link();
    self_record::write(&h.rs, PID, 5, Some(&link)).unwrap();
    assert!(self_record::follows_install(&h.rs, PID, &link));
    assert!(!self_record::follows_install(&h.rs, PID + 1, &link));
    assert!(!self_record::follows_install(&h.rs, PID, &h.release));
    assert!(self_record::honours_hold(&h.rs, PID));
    self_record::write(&h.rs, PID, 5, None).unwrap();
    assert!(!self_record::follows_install(&h.rs, PID, &link));
}

#[test]
fn status_promises_a_switch_only_for_a_rotator_that_follows_the_link() {
    let h = Host::new();
    let link = h.link();
    self_record::write(&h.rs, PID, 5, Some(&link)).unwrap();
    assert_eq!(h.status(), BinaryLine::Current);
    h.install(0o755);
    assert_eq!(h.status(), BinaryLine::Switches(PID));
    self_record::stop_following(&h.rs, PID).unwrap();
    assert_eq!(h.status(), BinaryLine::Restart(PID));
}

/// A rotator spawned from a development build: its watch records what
/// `tracked_path` gives it, nothing, so status never promises a switch,
/// even when a record from an older build names its `argv[0]` path.
#[test]
fn status_tells_a_rotator_started_from_another_build_to_restart() {
    let h = Host::new();
    let dev = h.dir.path().join("checkout/target/release/amplihack");
    executable(&dev, b"dev build");
    h.run_from(&dev);
    self_record::write(&h.rs, PID, 5, h.tracked().as_deref()).unwrap();
    assert_eq!(h.status(), BinaryLine::Restart(PID));
    self_record::write(&h.rs, PID, 5, Some(&dev)).unwrap();
    assert_eq!(h.status(), BinaryLine::Restart(PID));
}

/// With the link missing or not executable, status compares with nothing
/// and never reports `current` against its own binary.
#[test]
fn status_never_counts_a_missing_installed_binary_as_current() {
    let h = Host::new();
    let link = h.link();
    self_record::write(&h.rs, PID, 5, Some(&link)).unwrap();
    fs::remove_file(&link).unwrap();
    let missing = BinaryLine::NoInstalled {
        pid: PID,
        link: Some(link.clone()),
    };
    assert_eq!(h.status(), missing);
    h.install(0o644);
    assert_eq!(h.status(), missing);
}

/// The `binary:` line takes the state `status` found: a rotator it reports
/// stale (its `argv[0]` has another file name, say) is not running here
/// either, though the pid file names a live process on another binary.
#[test]
fn the_binary_line_agrees_with_the_state_status_found() {
    let h = Host::new();
    self_record::write(&h.rs, PID, 5, Some(&h.link())).unwrap();
    h.install(0o755);
    let line = |state| status_line(state, &h.rs, Some(&h.home), &h.proc_root);
    assert_eq!(line(DaemonState::Stale), BinaryLine::NotRunning);
    assert_eq!(line(DaemonState::Stopped), BinaryLine::NotRunning);
    assert_eq!(line(DaemonState::Running(PID)), BinaryLine::Switches(PID));
}

/// Each case of a rotator on another binary has its own word, so a
/// rotator that never tracked the link is not called replaced.
#[test]
fn each_other_binary_case_has_its_own_word() {
    let word = |l: BinaryLine| {
        let text = l.to_string();
        text.split(';').next().unwrap().to_string()
    };
    let words = [
        word(BinaryLine::Switches(PID)),
        word(BinaryLine::Restart(PID)),
        word(BinaryLine::NoInstalled {
            pid: PID,
            link: None,
        }),
        word(BinaryLine::Current),
    ];
    for (i, a) in words.iter().enumerate() {
        for b in &words[i + 1..] {
            assert_ne!(a, b);
        }
    }
}
