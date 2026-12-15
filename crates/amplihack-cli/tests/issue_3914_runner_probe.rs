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
//! The first three tests call the probe directly. The probe's deadline
//! reads elapsed time through a test hook that can add an hour to it, so the
//! tests show which wait reads the clock without waiting for one. The
//! process test runs the real `amplihack recipe run`, under Claude and under
//! Codex, against a stub runner whose capability answer never comes, and
//! stops it with a signal: a run whose probe had a deadline would already
//! have failed on it.
//!
//! The process test needs the `test-support` build of `amplihack`, the one
//! `amplihack_bin()` gives when `AMPLIHACK_TEST_BINARY` is unset. Only that
//! build reads `AMPLIHACK_TEST_PROBE_CLOCK_SKEW_SECS`, so only with it does a
//! probe deadline put back at either call site fail the test. With another
//! binary the test still passes on a fixed product.

#![cfg(target_os = "linux")]

use crate::support::amplihack_bin::amplihack_bin;
use crate::support::events::{await_line, mkfifo, open_ready};
use crate::support::exec_stub::write_executable;
use crate::support::profile_rotate::pidfd_open;
use crate::support::runner_probe::{self, Ended, Until};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::fd::AsRawFd;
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
    let error = runner_probe::testing::with_elapsed_skew(Duration::from_secs(3600), || {
        runner_probe::capture_until(&probe, Until::Deadline)
    })
    .expect_err("an unanswered probe ends at its deadline");
    assert_eq!(error.downcast_ref::<Ended>(), Some(&Ended::Deadline));
}

#[test]
fn a_probe_ends_when_its_caller_is_stopped() {
    let dir = tempfile::tempdir().unwrap();
    // Never released: the stop is all that can end it.
    let (probe, _go) = gated_probe(dir.path());
    let error = runner_probe::capture_until(&probe, Until::Stopped(&|| true))
        .expect_err("a stopped caller ends the probe");
    assert_eq!(error.downcast_ref::<Ended>(), Some(&Ended::Stopped));
}

/// A cleanup that fails after the wait has ended is added to the wait's
/// error, and the cause stays readable: before the fix both were formatted
/// into one new message, and `Ended` was lost whenever the kill and reap of
/// the probe overran their own limit.
#[test]
fn a_failed_cleanup_keeps_the_cause_of_the_end() {
    let dir = tempfile::tempdir().unwrap();
    let (probe, _go) = gated_probe(dir.path());
    let error = runner_probe::testing::with_cleanup_result_hook(
        || anyhow::bail!("injected probe cleanup failure"),
        || runner_probe::capture_until(&probe, Until::Stopped(&|| true)),
    )
    .expect_err("a stopped caller ends the probe");
    assert_eq!(error.downcast_ref::<Ended>(), Some(&Ended::Stopped));
    assert_eq!(
        error.chain().count(),
        2,
        "the cleanup failure is kept: {error:#}"
    );
}

#[test]
fn the_clock_skew_knob_reads_whole_seconds_from_1_to_3600_and_nothing_else() {
    assert_eq!(runner_probe::clock_skew(None), Duration::ZERO, "unset");
    for valid in ["1", "3600", "0042"] {
        let secs = valid.parse().unwrap();
        assert_eq!(
            runner_probe::clock_skew(Some(valid)),
            Duration::from_secs(secs),
            "{valid:?}"
        );
    }
    for invalid in [
        "",
        "0",
        "3601",
        "+5",
        "-5",
        " 5",
        "5 ",
        "5s",
        "1.5",
        "\u{0665}",
        "18446744073709551616",
        "99999999999999999999999",
    ] {
        assert_eq!(
            runner_probe::clock_skew(Some(invalid)),
            Duration::ZERO,
            "{invalid:?}"
        );
    }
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
    // Under Codex the run asks the runner twice: once to check that it can
    // run Codex steps, then for the report it keeps. Claude skips the first.
    for agent in ["claude", "codex"] {
        stop_a_run_while_its_probe_waits(agent);
    }
}

fn stop_a_run_while_its_probe_waits(agent: &str) {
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
        .env("AMPLIHACK_AGENT_BINARY", agent)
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
    // Opened before another thread can reap the child, so the signal below
    // reaches this process or none, never a process that reused its id.
    let pidfd = pidfd_open(child.id() as i32).expect("a pidfd for the run");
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
        "{agent}: the run must reach its probe:\n{}",
        fs::read_to_string(&log).unwrap_or_default()
    );
    // SAFETY: pidfd_send_signal takes a pidfd this test owns, a signal
    // number, a null info pointer and zero flags.
    let sent = unsafe {
        libc::syscall(
            libc::SYS_pidfd_send_signal,
            pidfd.as_raw_fd(),
            libc::SIGTERM,
            std::ptr::null::<libc::siginfo_t>(),
            0,
        )
    };
    assert_eq!(sent, 0, "{agent}: {}", std::io::Error::last_os_error());
    let status = done_rx.recv().expect("the waiter reports the exit");
    waiter.join().unwrap();
    assert_eq!(
        status.code(),
        Some(128 + libc::SIGTERM),
        "{agent}: a stop during the probe ends the run with the signal's status:\n{}",
        fs::read_to_string(&log).unwrap_or_default()
    );
}
