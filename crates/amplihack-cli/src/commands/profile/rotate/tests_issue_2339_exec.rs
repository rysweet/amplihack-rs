//! Issue #2339: the re-exec step in a real process. This test binary runs
//! itself as a helper child; the helper calls [`super::exec`] with a fake
//! installed binary, a script that records its pid, the root variable it
//! got and its arguments. The
//! script exits at once, so no rotator is left running. A second helper
//! calls it with a target that cannot be executed and then writes to a
//! closed pipe, which kills the helper unless SIGPIPE is still ignored (I8).

use std::ffi::OsString;
use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};

use crate::commands::profile::store::ROOT_ENV;

const DIR_ENV: &str = "AMPLIHACK_TEST_2339_EXEC_DIR";

fn argv() -> Vec<OsString> {
    [
        "amplihack",
        "profile",
        "rotate",
        "watch",
        "--interval",
        "60",
        "--spawned",
        "--supervised=rotator.service",
    ]
    .map(OsString::from)
    .into()
}

/// The child half of [`re_exec_keeps_the_pid_and_the_argv_and_pins_the_root`],
/// not a test of its own. Without the variable it returns at once.
#[test]
#[ignore = "child half of re_exec_keeps_the_pid_and_the_argv_and_pins_the_root"]
fn exec_helper_for_issue_2339() {
    let Some(dir) = std::env::var_os(DIR_ENV) else {
        return;
    };
    let dir = PathBuf::from(dir);
    let e = super::exec(&dir.join("installed"), &argv(), &dir.join("root"));
    panic!("exec returned: {e}");
}

/// Runs the ignored test `name` of this module in a child of this test
/// binary, with [`DIR_ENV`] set to `dir`, and returns its pid and status.
fn run_helper(name: &str, dir: &Path) -> (u32, ExitStatus) {
    let module = module_path!()
        .split_once("::")
        .map_or(module_path!(), |(_, rest)| rest);
    let helper = format!("{module}::{name}");
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", &helper, "--ignored", "--test-threads=1"])
        .current_dir(dir)
        .env(DIR_ENV, dir)
        .env_remove(ROOT_ENV)
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let pid = child.id();
    (pid, child.wait().unwrap())
}

/// The child half of [`failed_exec_leaves_sigpipe_ignored`], not a test of
/// its own. Without the variable it returns at once.
#[test]
#[ignore = "child half of failed_exec_leaves_sigpipe_ignored"]
fn failed_exec_helper_for_issue_2339() {
    let Some(dir) = std::env::var_os(DIR_ENV) else {
        return;
    };
    let dir = PathBuf::from(dir);
    let e = super::exec(&dir.join("installed"), &argv(), &dir.join("root"));
    assert_eq!(e.kind(), std::io::ErrorKind::PermissionDenied, "{e}");
    let (reader, mut writer) = std::io::pipe().unwrap();
    drop(reader);
    let w = writer.write(b"get_usage\n").unwrap_err();
    assert_eq!(w.kind(), std::io::ErrorKind::BrokenPipe, "{w}");
}

#[test]
fn failed_exec_leaves_sigpipe_ignored() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("installed");
    fs::write(&target, "#!/bin/sh\nexit 0\n").unwrap();
    fs::set_permissions(&target, fs::Permissions::from_mode(0o644)).unwrap();

    let (_, status) = run_helper("failed_exec_helper_for_issue_2339", dir.path());
    assert_eq!(status.signal(), None, "the helper was killed by a signal");
    assert!(status.success(), "{status}");
}

/// I2 and I3. The ledger is not asserted here: the script never opens it.
/// The test that runs the built binary (`tests/issue_2339_follow.rs`) runs
/// a rotator across the re-exec.
#[test]
fn re_exec_keeps_the_pid_and_the_argv_and_pins_the_root() {
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("installed");
    let body = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$$\" \"${ROOT_ENV}\" \"$@\" > \"$(dirname \"$0\")/out\"\n"
    );
    fs::write(&script, body).unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();

    let (pid, status) = run_helper("exec_helper_for_issue_2339", dir.path());
    assert!(status.success(), "{status}");

    let out = fs::read_to_string(dir.path().join("out")).unwrap();
    let mut lines = out.lines();
    assert_eq!(lines.next(), Some(pid.to_string().as_str()), "same pid");
    let root = dir.path().join("root");
    assert_eq!(lines.next(), root.to_str(), "the root is pinned");
    let rest: Vec<OsString> = lines.map(OsString::from).collect();
    assert_eq!(rest, argv()[1..], "same arguments");
}
