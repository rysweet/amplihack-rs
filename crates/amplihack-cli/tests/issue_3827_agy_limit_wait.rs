//! Issue #3827: a goal-loop run on agy waits out a usage limit the way the
//! other harnesses do, but never watches agy's sign-in.
//!
//! The owner's agy sign-in stays in place and is never read, listed or
//! copied. So `recipe guidance limit-wait --harness agy` ends at the reset
//! the stop stated, on guidance, or on the owner's stop, and its watch is an
//! amplihack folder in the work root. Each test uses a private `HOME` and
//! work root, with `AMPLIHACK_HOME` and `CODEX_HOME` unset. No test starts
//! agy. The assertions read the exit status and the JSON event printed.

#![cfg(unix)]

use crate::isolated_amplihack::isolated;
use crate::support::amplihack_bin::amplihack_bin;
use crate::support::wait::output_within;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::process::Stdio;

#[test]
fn an_agy_limit_wait_with_a_past_reset_ends_at_once_on_the_reset() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let home = tmp.path().join("home");
    let work_root = tmp.path().join("work");
    for dir in [&home, &work_root] {
        fs::create_dir(dir).expect("mkdir");
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).expect("chmod");
    }
    let mut cmd = isolated(amplihack_bin());
    cmd.args([
        "recipe",
        "guidance",
        "limit-wait",
        "--harness",
        "agy",
        "--reset-at=1",
    ])
    .env("HOME", &home)
    .env("AMPLIHACK_WORK_ROOT", &work_root)
    .env_remove("AMPLIHACK_HOME")
    .env_remove("CODEX_HOME")
    .env_remove("AMPLIHACK_AGENT_BINARY")
    .stdin(Stdio::null());
    let out = output_within("limit-wait --harness agy", &mut cmd);
    assert!(out.status.success(), "{out:?}");
    let event: serde_json::Value = String::from_utf8_lossy(&out.stdout)
        .lines()
        .rev()
        .find_map(|l| serde_json::from_str(l).ok())
        .unwrap_or_else(|| panic!("an event line: {out:?}"));
    assert_eq!(event["event"], "limit-reset", "{out:?}");
    // agy's own folders in HOME were never made or touched.
    assert!(!home.join(".gemini").exists(), "{out:?}");
    assert!(!home.join(".antigravity").exists(), "{out:?}");
}
