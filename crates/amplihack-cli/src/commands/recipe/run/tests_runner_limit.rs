//! Issue #3869: no clock ends a recipe run.
//!
//! `AMPLIHACK_RECIPE_RUNNER_TIMEOUT_SECS` has no effect. Whatever it holds,
//! unset, `0`, a positive number, a malformed value or bytes that are not
//! UTF-8, the runner starts and only its own exit or a stop signal ends the
//! run. Each run test uses a stand-in runner that blocks on a FIFO and the
//! executor's virtual clock, so no test waits for real time to pass.
//!
//! The same stand-in records the arguments it received and whether the
//! variable reached it: the runner is started with `--timeout-action report`,
//! so a step's own `timeout:` kills nothing, and the variable is removed from
//! its environment, so a nested `recipe run` does not warn again.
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
/// runner exit 0, and the run ends with the runner's own success, in the
/// returned result and in the final record.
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
    let argv = temp.path().join("argv");
    let seen = temp.path().join("seen");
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
            "#!/bin/sh\n{CAPABILITIES}for a in \"$@\"; do echo \"$a\" >> '{argv}'; done\n\
             printf '%s' \"${{{TIMEOUT_ENV}+present}}\" > '{seen}'\n\
             echo ready > '{ready}'\nread _go < '{hold}'\n\
             echo '{{\"recipe_name\":\"no-limit-probe\",\"success\":true,\"step_results\":[],\"context\":{{}}}}'\n",
            ready = ready.display(),
            hold = hold.display(),
            argv = argv.display(),
            seen = seen.display(),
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
    let status = result.log_pointer.as_ref().map(|p| p.status.as_str());
    assert_eq!(
        status,
        Some(super::correlation::RecipeRunFinalStatus::Success.as_str()),
        "{shown:?}: the final record should be the runner's success"
    );

    let args = std::fs::read_to_string(&argv).expect("the stand-in records its arguments");
    let args: Vec<&str> = args.lines().collect();
    assert!(
        args.windows(2).any(|w| w == ["--timeout-action", "report"]),
        "{shown:?}: the runner must start with --timeout-action report: {args:?}"
    );
    assert_eq!(
        std::fs::read_to_string(&seen).expect("the stand-in records the variable"),
        "",
        "{shown:?}: the variable must not reach the runner"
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

/// Ruling 4 on #3869: a finished run is recorded by the runner's result, not
/// by when every holder of its stdout closes it. The stand-in runner starts a
/// descendant in a session of its own, which keeps the runner's stdout open
/// and waits on a FIFO the test holds. The runner waits on a second FIFO
/// until the descendant has left its process group, so the group teardown
/// after the runner's exit cannot reach it, then writes its result and exits 0.
/// The run must end with that success, in the result and the final record,
/// while the descendant still holds the pipe. The test releases it after.
#[test]
fn a_descendant_holding_stdout_does_not_fail_a_finished_run() {
    let _guard = crate::test_support::home_env_lock()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let (mut env, _work_root) = fixture_env();
    env.clear(TIMEOUT_ENV);

    let temp = tempfile::tempdir().expect("failed to create temp dir");
    let runner = temp.path().join("recipe-runner-rs");
    let hold = temp.path().join("hold");
    let holder = temp.path().join("holder.pid");
    let left = temp.path().join("left");
    mkfifo(&hold);
    mkfifo(&left);
    // The test holds both ends. Dropping them on any way out of the test
    // closes the FIFO's last writer, so the descendant's read ends too.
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
            "#!/bin/sh\n{CAPABILITIES}setsid sh -c \"echo left > '{left}'; read _go < '{hold}'\" 2>/dev/null &\n\
             echo $! > '{holder}'\n\
             read _left < '{left}'\n\
             echo '{{\"recipe_name\":\"stdout-holder-probe\",\"success\":true,\"step_results\":[],\"context\":{{}}}}'\n\
             exit 0\n",
            hold = hold.display(),
            holder = holder.display(),
            left = left.display(),
        ),
    );
    let recipe = temp.path().join("recipe.yaml");
    std::fs::write(&recipe, "name: stdout-holder-probe\nsteps: []\n")
        .expect("failed to write recipe");
    env.assign("RECIPE_RUNNER_RS_PATH", &runner);

    let dir = temp.path().to_path_buf();
    let mut worker = RunnerWorker::spawn(None, false, move || {
        super::execute_recipe_via_rust_for_test(
            &recipe,
            &BTreeMap::new(),
            false,
            true,
            &dir,
            &[],
            None,
        )
        .map_err(|err| format!("{err:#}"))
    });
    let result = worker.wait();
    let pid: i32 = std::fs::read_to_string(&holder)
        .expect("the stand-in records its descendant")
        .trim()
        .parse()
        .expect("a pid");
    // SAFETY: signal 0 only checks that the descendant still exists.
    let still_holding = unsafe { libc::kill(pid, 0) } == 0;
    hold_writer
        .write_all(b"go\n")
        .expect("release the descendant");
    let result = result.unwrap_or_else(|error| panic!("the finished run failed: {error}"));
    assert!(still_holding, "the descendant should outlive the run");
    assert!(
        result.success,
        "the run should end with the runner's success"
    );
    assert_eq!(
        result.log_pointer.as_ref().map(|p| p.status.as_str()),
        Some(super::correlation::RecipeRunFinalStatus::Success.as_str()),
        "the final record should be the runner's success"
    );
}

/// Ruling 6 on #3869: the step-timeout flag and variable have no effect, and
/// one line says so when either is set. Nothing is written when neither is.
#[test]
fn the_step_timeout_warning_is_one_line_when_a_value_is_set() {
    let _guard = crate::test_support::home_env_lock()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let (mut env, _work_root) = fixture_env();
    let warned = |flag: Option<u64>| {
        let mut out = Vec::new();
        super::warn_if_step_timeout_set(flag, None, &mut out);
        String::from_utf8(out).expect("the warning is UTF-8")
    };
    env.clear(super::limit_warnings::STEP_TIMEOUT_ENV);
    assert_eq!(warned(None), "");
    for flag in [0, 1800] {
        assert_eq!(
            warned(Some(flag)).lines().count(),
            1,
            "--step-timeout {flag}"
        );
    }
    env.assign(super::limit_warnings::STEP_TIMEOUT_ENV, "600");
    assert_eq!(warned(None).lines().count(), 1, "the variable set");
    assert_eq!(warned(Some(600)).lines().count(), 1, "both set");
}
