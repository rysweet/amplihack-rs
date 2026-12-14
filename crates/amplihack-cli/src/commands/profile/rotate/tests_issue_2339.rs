//! Issue #2339: a running rotator follows the installed binary. A fake
//! `/proc` (`self/exe` as a hard link, which keeps the inode that ran, as
//! the real link does) and a fake installed binary in a temporary home.
//! Asserts on decisions and records only.

use super::super::inflight::InFlight;
use super::super::ledger::RotateState;
use super::super::self_record;
use super::{Step, decide, holds_own_pid, installed_link, tracked_path};
use amplihack_utils::rotator_status::{RotatorBinary, rotator_binary};
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

const PID: u32 = 4242;
const WATCH: &[u8] = b"amplihack\0profile\0rotate\0watch\0--spawned\0";

fn executable(p: &Path, bytes: &[u8]) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, bytes).unwrap();
    fs::set_permissions(p, fs::Permissions::from_mode(0o755)).unwrap();
}

fn private_dir(p: &Path) {
    fs::create_dir_all(p).unwrap();
    fs::set_permissions(p, fs::Permissions::from_mode(0o700)).unwrap();
}

/// A home whose published link points at a release binary, as install
/// leaves it (issue #1954), and a `/proc` whose `self/exe` is that binary.
struct Host {
    _dir: tempfile::TempDir,
    home: PathBuf,
    release: PathBuf,
    proc_root: PathBuf,
}

impl Host {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let release = dir.path().join("releases/one/bin/amplihack");
        executable(&release, b"build one");
        fs::create_dir_all(installed_link(&home).parent().unwrap()).unwrap();
        symlink(&release, installed_link(&home)).unwrap();
        let proc_root = dir.path().join("proc");
        fs::create_dir_all(proc_root.join("self")).unwrap();
        fs::hard_link(&release, proc_root.join("self/exe")).unwrap();
        Self {
            home,
            release,
            proc_root,
            _dir: dir,
        }
    }

    fn link(&self) -> PathBuf {
        installed_link(&self.home)
    }

    fn tracked(&self) -> Option<PathBuf> {
        tracked_path(&self.home, Some(self.release.as_os_str()), &self.proc_root)
    }

    /// Install a new release and switch the link to it by rename.
    fn install(&self, mode: u32) -> PathBuf {
        let next = self
            .release
            .parent()
            .unwrap()
            .join("../../two/bin/amplihack");
        executable(&next, b"build two");
        fs::set_permissions(&next, fs::Permissions::from_mode(mode)).unwrap();
        let staged = self.link().with_extension("next");
        symlink(&next, &staged).unwrap();
        fs::rename(&staged, self.link()).unwrap();
        next
    }

    fn decide(&self, quiet: bool, stop: bool) -> Step {
        let tracked = self.tracked();
        decide(
            tracked.as_deref(),
            &self.proc_root,
            || quiet,
            &AtomicBool::new(stop),
        )
    }
}

#[test]
fn the_published_link_is_tracked_before_the_release_path() {
    let h = Host::new();
    assert_eq!(h.tracked(), Some(h.link()));
}

#[test]
fn an_absolute_argv0_is_tracked_when_no_link_is_published() {
    let h = Host::new();
    fs::remove_file(h.link()).unwrap();
    assert_eq!(h.tracked(), Some(h.release.clone()));
    let relative = Path::new("amplihack").as_os_str();
    assert_eq!(tracked_path(&h.home, Some(relative), &h.proc_root), None);
}

#[test]
fn a_rotator_running_another_binary_tracks_nothing() {
    let h = Host::new();
    let other = h.proc_root.parent().unwrap().join("dev/amplihack");
    executable(&other, b"dev build");
    fs::remove_file(h.proc_root.join("self/exe")).unwrap();
    fs::hard_link(&other, h.proc_root.join("self/exe")).unwrap();
    assert_eq!(h.tracked(), None);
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
        &h.proc_root,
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
    let tracked = tracked_path(&h.home, None, &h.proc_root);
    assert_eq!(tracked, Some(file.clone()));
    let staged = file.with_extension("new");
    executable(&staged, b"build two");
    fs::rename(&staged, &file).unwrap();
    let step = decide(
        tracked.as_deref(),
        &h.proc_root,
        || true,
        &AtomicBool::new(false),
    );
    assert_eq!(step, Step::Reexec(file));
}

#[test]
fn a_missing_or_unexecutable_installed_binary_does_not_re_execute() {
    let h = Host::new();
    let tracked = h.tracked();
    let at = |stop| {
        decide(
            tracked.as_deref(),
            &h.proc_root,
            || true,
            &AtomicBool::new(stop),
        )
    };
    h.install(0o644);
    assert_eq!(at(false), Step::Unusable);
    fs::remove_file(h.link()).unwrap();
    assert_eq!(at(false), Step::Unusable);
}

#[test]
fn a_set_stop_flag_does_not_re_execute() {
    let h = Host::new();
    let tracked = h.tracked();
    h.install(0o755);
    let step = decide(
        tracked.as_deref(),
        &h.proc_root,
        || true,
        &AtomicBool::new(true),
    );
    assert_eq!(step, Step::Stay);
}

#[test]
fn reads_in_flight_defer_the_re_exec() {
    let h = Host::new();
    let tracked = h.tracked();
    h.install(0o755);
    let step = decide(
        tracked.as_deref(),
        &h.proc_root,
        || false,
        &AtomicBool::new(false),
    );
    assert_eq!(step, Step::Defer);
}

#[test]
fn no_proc_tracks_nothing_and_never_re_executes() {
    let h = Host::new();
    let gone = h.proc_root.join("absent");
    assert_eq!(
        tracked_path(&h.home, Some(h.release.as_os_str()), &gone),
        None
    );
    h.install(0o755);
    let link = h.link();
    let step = decide(Some(&link), &gone, || true, &AtomicBool::new(false));
    assert_eq!(step, Step::Stay);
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
fn the_rotator_records_whether_it_follows_an_install() {
    let root = tempfile::tempdir().unwrap();
    let rs = RotateState::new(root.path());
    rs.ensure().unwrap();
    self_record::write(&rs, PID, 5, true).unwrap();
    assert!(self_record::follows_install(&rs, PID));
    assert!(!self_record::follows_install(&rs, PID + 1));
    assert!(self_record::honours_hold(&rs, PID));
    self_record::write(&rs, PID, 5, false).unwrap();
    assert!(!self_record::follows_install(&rs, PID));
}

#[test]
fn status_counts_a_missing_installed_binary_as_replaced() {
    let h = Host::new();
    let root = tempfile::tempdir().unwrap();
    let rs = RotateState::new(root.path());
    rs.ensure().unwrap();
    rs.write("rotate.pid", format!("{PID}\n").as_bytes())
        .unwrap();
    let pid_dir = h.proc_root.join(PID.to_string());
    private_dir(&pid_dir);
    fs::write(pid_dir.join("cmdline"), WATCH).unwrap();
    fs::hard_link(&h.release, pid_dir.join("exe")).unwrap();
    let link = h.link();
    let at = |p: &Path| rotator_binary(&rs.pid, &h.proc_root, Some(p));
    assert_eq!(at(&link), RotatorBinary::Current);
    h.install(0o755);
    assert_eq!(at(&link), RotatorBinary::Replaced(PID));
    fs::remove_file(&link).unwrap();
    assert_eq!(at(&link), RotatorBinary::Replaced(PID));
}
