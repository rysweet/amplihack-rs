//! Issue #3914, item 3: a recipe run's capability probe is not ended by time.
//!
//! Every `amplihack recipe run` asks its runner for `--capabilities` before
//! it runs a step. That wait ended after ten seconds. On a heavily loaded host
//! a goal loop's nested turn run passed that limit, failed before its first
//! step and wrote no `decision.json`; the loop then ran a second turn, so
//! `issue_3129_goal_loop::merge_authority` found no turn-001 decision. A
//! recipe run now waits for the runner's answer until the run is stopped, as
//! it waits for the runner itself.
//!
//! The first two tests call the probe directly. The probe's deadline reads
//! elapsed time through a test hook that can add an hour to it, so the tests
//! show which wait reads the clock without waiting for one. The last runs
//! the real `amplihack recipe run` (its `test-support` build, whose probe
//! clock reads an hour ahead) against a stub runner whose capability answer
//! never comes, and stops it with a signal: a run whose probe had a deadline
//! would already have failed on it.

#![cfg(target_os = "linux")]

use crate::support::amplihack_bin::amplihack_bin;
use crate::support::events::{await_line, mkfifo, open_ready};
use crate::support::exec_stub::write_executable;
use crate::support::runner_probe::{self, Until};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::process::Stdio;
use std::sync::mpsc;
use std::time::Duration;

const ANSWER: &str = "answer\n";

/// A probe that answers only after a line arrives on `$GO`.
fn gated_probe(dir: &Path) -> (std::path::PathBuf, std::path::PathBuf) {
    let go = dir.join("go");
    mkfifo(&go);
    let probe = dir.join("probe");
    write_executable(
        &probe,
        format!(
            "#!/bin/sh\nread _ < '{}'\nprintf '{}'\n",
            go.display(),
            ANSWER.replace('\n', "\\n")
        ),
        0o700,
    );
    (probe, go)
}

#[test]
fn a_probe_bounded_by_its_callers_stop_is_not_ended_by_elapsed_time() {
    let dir = tempfile::tempdir().unwrap();
    let (probe, go) = gated_probe(dir.path());
    // The first look at the stop opens the gate. The open blocks until the
    // probe has opened its end, so the line is never lost.
    let released = std::cell::Cell::new(false);
    let stopped = || {
        if !released.replace(true) {
            let mut gate = OpenOptions::new().write(true).open(&go).unwrap();
            gate.write_all(b"go\n").unwrap();
        }
        false
    };
    let output = runner_probe::testing::with_elapsed_skew(Duration::from_secs(3600), || {
        runner_probe::capture_until(&probe, Until::Stopped(&stopped))
    })
    .expect("a probe whose caller is not stopped is waited for");
    assert!(output.status.success());
    assert_eq!(output.stdout, ANSWER.as_bytes());
}

#[test]
fn the_start_up_probe_keeps_its_deadline() {
    let dir = tempfile::tempdir().unwrap();
    // Never released: the deadline, an hour past, is all that can end it.
    let (probe, _go) = gated_probe(dir.path());
    let result = runner_probe::testing::with_elapsed_skew(Duration::from_secs(3600), || {
        runner_probe::capture_until(&probe, Until::Deadline)
    });
    assert!(result.is_err());
}

#[test]
fn a_probe_ends_when_its_caller_is_stopped() {
    let dir = tempfile::tempdir().unwrap();
    // Never released: the stop is all that can end it.
    let (probe, _go) = gated_probe(dir.path());
    assert!(runner_probe::capture_until(&probe, Until::Stopped(&|| true)).is_err());
}

/// The stub runner: on `--capabilities` it says `probing` on `$READY` and
/// then waits on `$HOLD`, which nothing writes. Anything else fails.
const STUB_RUNNER: &str = r#"#!/bin/sh
case "$*" in
  --capabilities)
    exec 9<>"$READY"
    trap 'st=$?; echo "exit:$st" >&9' EXIT
    echo probing >&9
    read _ < "$HOLD"
    ;;
esac
exit 1
"#;

const RECIPE: &str = r#"name: issue-3914-probe
description: One step that the run never reaches
version: 1.0.0
context: {}
steps:
  - id: only
    type: bash
    command: "true"
"#;

#[test]
fn a_recipe_run_stopped_while_its_runner_probe_waits_ends_with_the_signal() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let (home, tools) = (root.join("home"), root.join("tools"));
    for dir in [&home, &tools] {
        fs::create_dir_all(dir).unwrap();
    }
    let (ready, hold) = (root.join("ready"), root.join("hold"));
    mkfifo(&ready);
    mkfifo(&hold);
    let runner = tools.join("recipe-runner-rs");
    write_executable(&runner, STUB_RUNNER, 0o755);
    let recipe = root.join("recipe.yaml");
    fs::write(&recipe, RECIPE).unwrap();
    let log = root.join("run.log");
    let ready_end = open_ready(&ready);

    let child = crate::isolated_amplihack::isolated(amplihack_bin())
        .args(["recipe", "run"])
        .arg(&recipe)
        .arg("-w")
        .arg(root)
        .current_dir(root)
        .env(
            "PATH",
            format!("{}:/usr/local/bin:/usr/bin:/bin", tools.display()),
        )
        .env("HOME", &home)
        .env("RECIPE_RUNNER_RS_PATH", &runner)
        .env("READY", &ready)
        .env("HOLD", &hold)
        .env("AMPLIHACK_TEST_PROBE_CLOCK_SKEW_SECS", "3600")
        .env("AMPLIHACK_AGENT_BINARY", "claude")
        .env("AMPLIHACK_HOME", home.join(".amplihack"))
        .env("AMPLIHACK_NONINTERACTIVE", "1")
        .env("AMPLIHACK_NO_FRESHNESS_CHECK", "1")
        .env("AMPLIHACK_SKIP_AUTO_INSTALL", "1")
        .env("AMPLIHACK_SKIP_POWER_STEERING", "1")
        .env("AMPLIHACK_SKIP_REFLECTION", "1")
        .stdin(Stdio::null())
        .stdout(fs::File::create(root.join("run.out")).unwrap())
        .stderr(fs::File::create(&log).unwrap())
        .spawn()
        .expect("start amplihack recipe run");
    let pid = child.id() as libc::pid_t;
    // A run that ends before its probe starts says so on the same FIFO, so
    // the wait below always ends.
    let (done_tx, done_rx) = mpsc::channel();
    let waiter = {
        let ready = ready.clone();
        std::thread::spawn(move || {
            let mut child = child;
            let status = child.wait().expect("wait for amplihack");
            // Non-blocking: once the test has read its line it holds no
            // read end, and this open then fails with ENXIO instead of waiting.
            if let Ok(mut end) = OpenOptions::new()
                .write(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(&ready)
            {
                let _ = writeln!(end, "run ended: {status}");
            }
            done_tx.send(status).unwrap();
        })
    };

    let line = await_line(ready_end, &ready, &log);
    assert_eq!(
        line,
        "probing",
        "the run must reach its probe:\n{}",
        fs::read_to_string(&log).unwrap_or_default()
    );
    // SAFETY: `pid` is the child spawned above, not yet reaped: the waiter
    // reaps it only after it exits, and it cannot exit before this signal
    // while its probe waits on a FIFO that nothing writes.
    assert_eq!(unsafe { libc::kill(pid, libc::SIGTERM) }, 0);
    let status = done_rx.recv().expect("the waiter reports the exit");
    waiter.join().unwrap();
    assert_eq!(
        status.code(),
        Some(128 + libc::SIGTERM),
        "a stop during the probe ends the run with the signal's status:\n{}",
        fs::read_to_string(&log).unwrap_or_default()
    );
}
