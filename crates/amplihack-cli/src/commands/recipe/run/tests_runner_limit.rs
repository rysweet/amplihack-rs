//! Issue #2022: the recipe runner has no default wall-clock limit.
//!
//! With `AMPLIHACK_RECIPE_RUNNER_TIMEOUT_SECS` unset, empty or `0`, no clock
//! ends the run: only the runner's exit or a stop signal does. A positive
//! value still sets a limit, with the same message as before. Any other value
//! is an error and the runner is never started.
//! Each run test uses a stand-in runner that blocks on a FIFO and the
//! executor's virtual clock, so no test waits for real time to pass.
#![cfg(target_os = "linux")]

use super::execute::{parse_runner_timeout, recipe_runner_timeout};
use super::failure_class::{FailureClass, classify_error};
use super::test_runner::RunnerWorker;
use std::collections::BTreeMap;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

const TIMEOUT_ENV: &str = "AMPLIHACK_RECIPE_RUNNER_TIMEOUT_SECS";
const CAPABILITIES: &str = "case \"$1\" in --capabilities) printf '%b\\n' '\\173\"schema_version\":1,\"version\":\"fixture\",\"capabilities\":[\"codex_exec\",\"durable_recovery_v1\"]\\175'; exit 0 ;; esac\n";

#[test]
fn parse_runner_timeout_reads_only_positive_whole_seconds_as_a_limit() {
    assert_eq!(parse_runner_timeout(None), Ok(None));
    assert_eq!(parse_runner_timeout(Some("")), Ok(None));
    assert_eq!(parse_runner_timeout(Some("   ")), Ok(None));
    assert_eq!(parse_runner_timeout(Some("0")), Ok(None));
    assert_eq!(
        parse_runner_timeout(Some("5")),
        Ok(Some(Duration::from_secs(5)))
    );
    assert_eq!(
        parse_runner_timeout(Some(" 7 ")),
        Ok(Some(Duration::from_secs(7)))
    );
    for invalid in ["abc", "-5", "1.5", "99999999999999999999999"] {
        assert_eq!(parse_runner_timeout(Some(invalid)), Err(()), "{invalid}");
    }
}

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
/// virtual clock. Virtual time moves on by seven hours, longer than the old
/// six-hour default, and the executor must still be polling the runner two
/// polls later. Releasing the FIFO then lets the runner exit 0.
fn run_is_not_stopped_by_a_clock(value: Option<&str>) {
    let _guard = crate::test_support::home_env_lock()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let (mut env, _work_root) = fixture_env();
    match value {
        Some(value) => env.assign(TIMEOUT_ENV, value),
        None => env.clear(TIMEOUT_ENV),
    }
    assert_eq!(
        recipe_runner_timeout().expect("a valid value"),
        None,
        "{value:?} sets no limit"
    );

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
        .map(|_| ())
        .map_err(|err| format!("{err:#}"));
        done.store(true, Ordering::SeqCst);
        result
    });
    crate::test_support::wait::wait_until(
        "the runner to start and the executor to read its clock",
        || ready.exists() && worker.clock_read(),
    );
    worker.advance(Duration::from_secs(7 * 60 * 60));
    worker.wait_for_polls_after("two polls after seven virtual hours", 2);
    assert!(
        !finished.load(Ordering::SeqCst),
        "{value:?}: the run ended while the runner was still waiting"
    );

    hold_writer
        .write_all(b"go\n")
        .expect("release the stand-in runner");
    let result = worker.wait();
    if let Err(error) = &result {
        assert!(
            !error.contains("timed out"),
            "{value:?}: a clock stopped the run: {error}"
        );
    }
    assert!(
        result.is_ok(),
        "{value:?}: the run should succeed: {result:?}"
    );
}

#[test]
fn with_no_variable_the_run_is_not_stopped_by_a_clock() {
    run_is_not_stopped_by_a_clock(None);
}

#[test]
fn zero_and_empty_set_no_limit() {
    for value in ["0", "", " "] {
        run_is_not_stopped_by_a_clock(Some(value));
    }
}

/// A value that is not a whole number of seconds is refused before the run
/// exists: whoever set the variable wanted a limit, so running with none
/// would hide the typo until the run had gone on too long. The refusal comes
/// before the run folder and the recovery record, so the work root stays
/// empty and the runner never starts.
#[test]
fn an_invalid_value_refuses_to_start_the_run() {
    use std::os::unix::ffi::OsStrExt;
    let _guard = crate::test_support::home_env_lock()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let (mut env, work_root) = fixture_env();
    let temp = tempfile::tempdir().expect("failed to create temp dir");
    let runner = temp.path().join("recipe-runner-rs");
    let started = temp.path().join("started");
    crate::test_support::write_executable(
        &runner,
        &format!(
            "#!/bin/sh\n{CAPABILITIES}echo started > '{started}'\n\
             echo '{{\"recipe_name\":\"invalid-limit-probe\",\"success\":true,\"step_results\":[],\"context\":{{}}}}'\n",
            started = started.display(),
        ),
    );
    let recipe = temp.path().join("recipe.yaml");
    std::fs::write(
        &recipe,
        "name: invalid-limit-probe\nsteps:\n  - id: echo\n    type: bash\n    command: echo hi\n",
    )
    .expect("failed to write recipe");
    env.assign("RECIPE_RUNNER_RS_PATH", &runner);

    let not_unicode = std::ffi::OsStr::from_bytes(b"6\xffh");
    let values: [&std::ffi::OsStr; 5] = [
        "abc".as_ref(),
        "-5".as_ref(),
        "1.5".as_ref(),
        "6h".as_ref(),
        not_unicode,
    ];
    for value in values {
        env.assign(TIMEOUT_ENV, value);
        let shown = value.to_string_lossy();
        let error = recipe_runner_timeout().expect_err("an invalid value is an error");
        let message = format!("{error:#}");
        assert!(message.contains(TIMEOUT_ENV), "{message}");
        assert!(message.contains(&*shown), "{message}");

        let mut out = Vec::new();
        let error = super::run_recipe_with(
            &recipe.display().to_string(),
            &[],
            false,
            false,
            "table",
            Some(&temp.path().display().to_string()),
            None,
            &super::RootSandboxPreflight {
                agent_binary: claude,
                decision: || amplihack_utils::root_sandbox::SkipPermissionsEnv::NotRoot,
                governor: None,
            },
            &mut out,
        )
        .expect_err("an invalid value stops the run before it starts");
        assert!(
            !started.exists(),
            "{shown}: the runner started despite an invalid limit"
        );
        let left: Vec<_> = std::fs::read_dir(work_root.path())
            .map(|entries| {
                entries
                    .map(|entry| entry.expect("read work root").path())
                    .collect()
            })
            .unwrap_or_default();
        assert!(
            left.is_empty(),
            "{shown}: the refused run left a run folder or recovery record: {left:?}"
        );
        let message = format!("{error:#}");
        let out = String::from_utf8_lossy(&out);
        assert!(message.contains(TIMEOUT_ENV), "{shown}: {message}\n{out}");
    }
}

fn claude(_: &Path) -> amplihack_utils::agent_binary::Resolution {
    amplihack_utils::agent_binary::Resolution {
        binary: "claude".to_string(),
        source: amplihack_utils::agent_binary::ResolutionSource::Env,
        context_file: None,
        unusable_contexts: Vec::new(),
        session_marker: None,
    }
}

#[test]
fn a_positive_value_stops_the_run_with_the_same_message() {
    let _guard = crate::test_support::home_env_lock()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let (mut env, _work_root) = fixture_env();
    env.assign(TIMEOUT_ENV, "1");
    assert_eq!(
        recipe_runner_timeout().expect("a valid value"),
        Some(Duration::from_secs(1))
    );

    let temp = tempfile::tempdir().expect("failed to create temp dir");
    let runner = temp.path().join("recipe-runner-rs");
    let hold = temp.path().join("hold");
    mkfifo(&hold);
    crate::test_support::write_executable(
        &runner,
        &format!(
            "#!/bin/sh\n{CAPABILITIES}read _hold < '{}'\n",
            hold.display()
        ),
    );
    let recipe = temp.path().join("recipe.yaml");
    std::fs::write(&recipe, "name: limit-probe\nsteps: []\n").expect("failed to write recipe");
    env.assign("RECIPE_RUNNER_RS_PATH", &runner);

    let dir = temp.path().to_path_buf();
    let mut worker = RunnerWorker::spawn(Some((&hold, 1)), true, move || {
        super::execute_recipe_via_rust_for_test(
            &recipe,
            &BTreeMap::new(),
            false,
            true,
            &dir,
            &[],
            None,
        )
        .map(|_| ())
    });
    worker.time_out_after_ready("the executor's first clock read", || true);
    let error = worker
        .wait()
        .expect_err("a 1 s limit stops a runner that never ends");
    let message = format!("{error:#}");
    assert!(
        message.starts_with("recipe-runner-rs timed out after 1s"),
        "{message}"
    );
    assert_eq!(classify_error(&error).class, FailureClass::Indeterminate);
}
