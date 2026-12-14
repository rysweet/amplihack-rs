//! Issue #2339: the re-exec step in a real process. This test binary runs
//! itself as a helper child; the helper calls [`super::exec`] with a fake
//! installed binary, a script that records its pid and arguments. The
//! script exits at once, so no rotator is left running.

use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Command;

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

/// The child half of [`re_exec_keeps_the_pid_the_argv_and_the_ledger`],
/// not a test of its own. Without the variable it returns at once.
#[test]
#[ignore = "child half of re_exec_keeps_the_pid_the_argv_and_the_ledger"]
fn exec_helper_for_issue_2339() {
    let Some(dir) = std::env::var_os(DIR_ENV) else {
        return;
    };
    let e = super::exec(&PathBuf::from(dir).join("installed"), &argv());
    panic!("exec returned: {e}");
}

#[test]
fn re_exec_keeps_the_pid_the_argv_and_the_ledger() {
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("installed");
    fs::write(
        &script,
        "#!/bin/sh\nprintf '%s\\n' \"$$\" \"$@\" > \"$(dirname \"$0\")/out\"\n",
    )
    .unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    let ledger = dir.path().join("rotate.json");
    fs::write(&ledger, br#"{"version":2}"#).unwrap();
    let before = fs::read(&ledger).unwrap();

    let module = module_path!()
        .split_once("::")
        .map_or(module_path!(), |(_, rest)| rest);
    let helper = format!("{module}::exec_helper_for_issue_2339");
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", &helper, "--ignored", "--test-threads=1"])
        .current_dir(dir.path())
        .env(DIR_ENV, dir.path())
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let pid = child.id();
    assert!(child.wait().unwrap().success());

    let out = fs::read_to_string(dir.path().join("out")).unwrap();
    let mut lines = out.lines();
    assert_eq!(lines.next(), Some(pid.to_string().as_str()), "same pid");
    let rest: Vec<OsString> = lines.map(OsString::from).collect();
    assert_eq!(rest, argv()[1..], "same arguments");
    assert_eq!(fs::read(&ledger).unwrap(), before, "ledger untouched");
}
