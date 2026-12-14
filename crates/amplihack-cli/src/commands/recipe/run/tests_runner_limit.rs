//! Issue #3869: no clock ends a recipe run.
//!
//! `AMPLIHACK_RECIPE_RUNNER_TIMEOUT_SECS` has no effect. Whatever it holds,
//! unset, `0`, a positive number, a malformed value or bytes that are not
//! UTF-8, the runner starts and only its own exit or a stop signal ends the
//! run. Each run test uses a stand-in runner that blocks on a FIFO and the
//! executor's virtual clock, so no test waits for real time to pass.
#![cfg(target_os = "linux")]

use super::test_runner::RunnerWorker;
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

const TIMEOUT_ENV: &str = "AMPLIHACK_RECIPE_RUNNER_TIMEOUT_SECS";
const CAPABILITIES: &str = "case \"$1\" in --capabilities) printf '%b\\n' '\\173\"schema_version\":1,\"version\":\"fixture\",\"capabilities\":[\"codex_exec\",\"durable_recovery_v1\"]\\175'; exit 0 ;; esac\n";

fn fixture_env() -> (
    crate::test_support::EnvGuard,
    crate::test_support::IsolatedWorkRoot,
) {
    let work_root = crate::test_support::IsolatedWorkRoot::new();
    let mut env = crate::test_support::EnvGuard::capture(&[]);
    env.assign("AMPLIHACK_AGENT_BINARY", "claude");
    for key in crate::test_support::OUTER_RUN_IDENTITY_VARS {
        env.clear(key);
    }
    (env, work_root)
}

fn mkfifo(path: &Path) {
    let status = std::process::Command::new("mkfifo")
        .arg(path)
        .status()
        .expect("failed to run mkfifo");
    assert!(status.success(), "mkfifo {} failed", path.display());
}

/// Runs a stand-in runner that writes `ready`, then waits for one line on a
/// FIFO the test holds, then reports success. The executor waits on a
/// virtual clock. Virtual time moves on by seven hours, longer than any limit
/// a caller set before #3869 in these tests, and the executor must still be
/// polling the runner two polls later. Releasing the FIFO then lets the
/// runner exit 0, and the run ends with the runner's own success.
fn run_is_not_stopped_by_a_clock(value: Option<&OsStr>) {
    let _guard = crate::test_support::home_env_lock()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let (mut env, _work_root) = fixture_env();
    match value {
        Some(value) => env.assign(TIMEOUT_ENV, value),
        None => env.clear(TIMEOUT_ENV),
    }

    let temp = tempfile::tempdir().expect("failed to create temp dir");
    let runner = temp.path().join("recipe-runner-rs");
    let ready = temp.path().join("ready");
    let hold = temp.path().join("hold");
    mkfifo(&hold);
    // The test holds both ends, so the runner's open does not block and its
    // read waits for the line the test writes.
    let _hold_reader = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&hold)
        .unwrap();
    let mut hold_writer = std::fs::OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&hold)
        .unwrap();
    crate::test_support::write_executable(
        &runner,
        &format!(
            "#!/bin/sh\n{CAPABILITIES}echo ready > '{ready}'\nread _go < '{hold}'\n\
             echo '{{\"recipe_name\":\"no-limit-probe\",\"success\":true,\"step_results\":[],\"context\":{{}}}}'\n",
            ready = ready.display(),
            hold = hold.display(),
        ),
    );
    let recipe = temp.path().join("recipe.yaml");
    std::fs::write(&recipe, "name: no-limit-probe\nsteps: []\n").expect("failed to write recipe");
    env.assign("RECIPE_RUNNER_RS_PATH", &runner);

    let dir = temp.path().to_path_buf();
    let finished = Arc::new(AtomicBool::new(false));
    let done = finished.clone();
    let mut worker = RunnerWorker::spawn(None, true, move || {
        let result = super::execute_recipe_via_rust_for_test(
            &recipe,
            &BTreeMap::new(),
            false,
            true,
            &dir,
            &[],
            None,
        )
        .map_err(|err| format!("{err:#}"));
        done.store(true, Ordering::SeqCst);
        result
    });
    let shown = value.map(OsStr::to_string_lossy);
    crate::test_support::wait::wait_until(
        "the runner to start and the executor to read its clock",
        || ready.exists() && worker.clock_read() || finished.load(Ordering::SeqCst),
    );
    assert!(
        ready.exists(),
        "{shown:?}: the run ended before the runner started: {:?}",
        worker.wait()
    );
    worker.advance(Duration::from_secs(7 * 60 * 60));
    worker.wait_for_polls_after("two polls after seven virtual hours", 2);
    assert!(
        !finished.load(Ordering::SeqCst),
        "{shown:?}: the run ended while the runner was still waiting: {:?}",
        worker.wait()
    );

    hold_writer
        .write_all(b"go\n")
        .expect("release the stand-in runner");
    let result = worker.wait();
    let result = result.unwrap_or_else(|error| panic!("{shown:?}: the run failed: {error}"));
    assert!(
        result.success,
        "{shown:?}: the run should end with the runner's success"
    );
}

#[test]
fn with_no_variable_the_run_is_not_stopped_by_a_clock() {
    run_is_not_stopped_by_a_clock(None);
}

#[test]
fn zero_and_empty_set_no_limit() {
    for value in ["0", "", " "] {
        run_is_not_stopped_by_a_clock(Some(value.as_ref()));
    }
}

/// T1: before #3869 a positive value stopped the run with
/// `recipe-runner-rs timed out after`. Now it has no effect.
#[test]
fn a_positive_value_no_longer_stops_the_run() {
    run_is_not_stopped_by_a_clock(Some("1".as_ref()));
}

/// T4: before #3869 a malformed value refused to start the run. Now the
/// runner starts and the run ends with the runner's own result.
#[test]
fn a_malformed_value_no_longer_stops_the_start() {
    let not_unicode = OsStr::from_bytes(b"6\xffh");
    let values: [&OsStr; 4] = ["6h".as_ref(), "abc".as_ref(), "1.5".as_ref(), not_unicode];
    for value in values {
        run_is_not_stopped_by_a_clock(Some(value));
    }
}

/// The start warning: one line naming the variable when it is present, with
/// any value, and nothing when it is unset.
#[test]
fn the_warning_is_one_line_when_the_variable_is_present() {
    let _guard = crate::test_support::home_env_lock()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let (mut env, _work_root) = fixture_env();
    let warned = || {
        let mut out = Vec::new();
        super::warn_if_runner_limit_set(&mut out);
        String::from_utf8(out).expect("the warning is UTF-8")
    };
    env.clear(TIMEOUT_ENV);
    assert_eq!(warned(), "");
    let not_unicode = OsStr::from_bytes(b"6\xffh");
    let values: [&OsStr; 4] = ["".as_ref(), "1".as_ref(), "6h".as_ref(), not_unicode];
    for value in values {
        env.assign(TIMEOUT_ENV, value);
        let text = warned();
        assert_eq!(text.lines().count(), 1, "{value:?}: {text}");
        assert!(text.contains(TIMEOUT_ENV), "{value:?}: {text}");
    }
}
