//! Issue #2339: `rotator_binary`, the shared check behind the `binary:`
//! line of `rotate status`. A fake `/proc` whose rotator `exe` is a hard
//! link, which keeps the inode that ran when the installed file is
//! replaced, as the real link does.

#![cfg(unix)]

use amplihack_utils::rotator_status::{
    DaemonState, RotatorBinary, pid_path, rotator_binary, rotator_binary_in,
};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

const PID: u32 = 4242;
const WATCH: &[u8] = b"amplihack\0profile\0rotate\0watch\0--spawned\0";

fn private_dir(p: &Path) {
    fs::create_dir_all(p).unwrap();
    fs::set_permissions(p, fs::Permissions::from_mode(0o700)).unwrap();
}

fn private_file(p: &Path, bytes: &[u8]) {
    fs::write(p, bytes).unwrap();
    fs::set_permissions(p, fs::Permissions::from_mode(0o600)).unwrap();
}

struct Fixture {
    dir: tempfile::TempDir,
    installed: PathBuf,
    pid_file: PathBuf,
    proc_root: PathBuf,
}

/// A root whose pid file names `PID`, an installed binary, and a `/proc`
/// whose `PID` is a rotator running that binary.
fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let installed = dir.path().join("bin/amplihack");
    fs::create_dir_all(installed.parent().unwrap()).unwrap();
    fs::write(&installed, b"build one").unwrap();
    let root = dir.path().join("root");
    let pid_file = pid_path(&root);
    private_dir(pid_file.parent().unwrap());
    private_file(&pid_file, format!("{PID}\n").as_bytes());
    let proc_root = dir.path().join("proc");
    let pid_dir = proc_root.join(PID.to_string());
    private_dir(&pid_dir);
    fs::write(pid_dir.join("cmdline"), WATCH).unwrap();
    fs::hard_link(&installed, pid_dir.join("exe")).unwrap();
    Fixture {
        dir,
        installed,
        pid_file,
        proc_root,
    }
}

impl Fixture {
    fn check(&self) -> RotatorBinary {
        rotator_binary(&self.pid_file, &self.proc_root, Some(&self.installed))
    }

    /// Replace the installed binary by rename, as an install does.
    fn install(&self) {
        let staged = self.dir.path().join("bin/amplihack.new");
        fs::write(&staged, b"build two").unwrap();
        fs::rename(&staged, &self.installed).unwrap();
    }
}

#[test]
fn a_rotator_on_the_installed_binary_is_current() {
    let f = fixture();
    assert_eq!(f.check(), RotatorBinary::Current);
}

#[test]
fn a_rotator_after_an_install_is_replaced() {
    let f = fixture();
    f.install();
    assert_eq!(f.check(), RotatorBinary::Replaced(PID));
}

#[test]
fn a_missing_installed_binary_counts_as_replaced() {
    let f = fixture();
    fs::remove_file(&f.installed).unwrap();
    assert_eq!(f.check(), RotatorBinary::Replaced(PID));
    let none = rotator_binary(&f.pid_file, &f.proc_root, None);
    assert_eq!(none, RotatorBinary::Replaced(PID));
}

#[test]
fn without_proc_the_binary_is_unknown() {
    let f = fixture();
    let gone = f.dir.path().join("no-proc");
    let at = rotator_binary(&f.pid_file, &gone, Some(&f.installed));
    assert_eq!(at, RotatorBinary::Unknown);
}

#[test]
fn no_running_rotator_is_not_running() {
    let f = fixture();
    let empty = f.dir.path().join("empty-proc");
    private_dir(&empty);
    let at = rotator_binary(&f.pid_file, &empty, Some(&f.installed));
    assert_eq!(at, RotatorBinary::NotRunning);
    fs::remove_file(&f.pid_file).unwrap();
    assert_eq!(f.check(), RotatorBinary::NotRunning);
}

/// The state the caller read governs: a rotator `status` found stale is
/// not running for the `binary:` line either, though the pid file names a
/// live process on another binary.
#[test]
fn the_callers_state_decides_whether_a_rotator_runs() {
    let f = fixture();
    f.install();
    let installed = Some(f.installed.as_path());
    let stale = rotator_binary_in(DaemonState::Stale, &f.proc_root, installed);
    assert_eq!(stale, RotatorBinary::NotRunning);
    let running = rotator_binary_in(DaemonState::Running(PID), &f.proc_root, installed);
    assert_eq!(running, RotatorBinary::Replaced(PID));
    let unknown = rotator_binary_in(DaemonState::Unverifiable, &f.proc_root, installed);
    assert_eq!(unknown, RotatorBinary::Unknown);
}
