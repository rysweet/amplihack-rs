//! Issue #4007: the start-or-warn check for the credit link is keyed on the
//! link record, intact or replaced, and runs after a one-shot
//! `profile rotate` as it does after `profile switch`.
//!
//! - A hand switch whose link a profile-side write then replaced still
//!   starts a rotator or warns.
//! - `rotate status` says a replaced link's put back waits for a running
//!   rotator, and names `rotate start`, when none runs.
//! - A watch that exits while a replaced link is recorded logs it. The test
//!   calls `log_on_exit`, the call `daemon::watch` makes after its loop, and
//!   a source guard checks that call stays there. `daemon::watch` itself is
//!   not run here: it registers signal handlers and sets the global
//!   `PROBE_CANCEL`, which other tests in this binary read.
//! - A one-shot cycle that leaves a link starts a rotator or warns, by the
//!   same gates; a dry run checks nothing.
//!
//! Every test uses temporary homes and roots, a fake process table and a
//! fake spawner whose pids are above Linux's `PID_MAX_LIMIT`, so no real
//! rotator is started or named. `env_lock` is held, with
//! `AMPLIHACK_CLAUDE_AUTO_SWITCH` cleared, wherever `paused` is read; it is
//! never held across `run_tuned`, which takes it itself.

use super::credit_link::{self, At};
use super::credit_link_watch::{
    after_cycle, after_switch, auto_switch_off, exit_line, log_on_exit, needs_rotator, status_lines,
};
use super::credit_link_words::{recorded, replaced, replaced_needs_rotator, replaced_waits};
use super::tests_issue_3988_watch::{
    EXE, FAKE_PID, RUNNING_PID, auto_switch_off_in, hand_switch_onto_spare, rotator_process,
    rotator_running,
};
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::{FakeExchange, Liveness};
use crate::commands::profile::rotate::autostart::{Deps, Outcome};
use crate::commands::profile::rotate::cycle::{CycleOutcome, Mode};
use crate::commands::profile::rotate::daemon::{DaemonState, Spawner};
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::{
    Fleet, clock, fleet, reporter, run_tuned,
};
use crate::commands::profile::rotate::decide::{Probed, Reading, Win, Windows};
use crate::commands::profile::rotate::ledger::RotateState;
use crate::commands::profile::rotate::settings::Settings;
use crate::commands::profile::rotate::tests_swap::{Env, env};
use crate::test_support::EnvGuard;
use crate::test_support::proc::FakeProc;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, MutexGuard};

const MOD_RS: &str = include_str!("mod.rs");
const DAEMON_RS: &str = include_str!("daemon.rs");

/// `env_lock`, with auto-switch's variable cleared so `paused` reads only
/// the fixture's settings file.
fn auto_switch_env() -> (MutexGuard<'static, ()>, EnvGuard) {
    let lock = crate::test_support::env_lock()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    (lock, EnvGuard::unset(["AMPLIHACK_CLAUDE_AUTO_SWITCH"]))
}

/// A write on the profile's side, by a rename as the agent CLI does,
/// replaces the link in `root/spare`.
fn replace_link(root: &Path, rs: &RotateState) {
    let p = root.join("spare").join(".credentials.json");
    let tmp = p.with_file_name(".credentials.json.tmp.4007");
    fs::write(&tmp, "{\"claudeAiOauth\":{\"accessToken\":\"X\"}}").unwrap();
    fs::rename(&tmp, &p).unwrap();
    assert_eq!(credit_link::load(rs).unwrap().unwrap().at(), At::Plain);
    assert_eq!(recorded(rs), Some(("spare".to_string(), At::Plain)));
}

struct Run {
    outcome: Option<Outcome>,
    stderr: String,
    spawned: u32,
}

/// Runs `check` with injected `vars`, auto-switch on, and a fake spawner
/// that records a rotator in `proc`.
fn check_with(
    home: &Path,
    proc: &Arc<FakeProc>,
    vars: &'static [(&'static str, &'static str)],
    check: impl FnOnce(Deps<'_>) -> Option<Outcome>,
) -> Run {
    let env = move |k: &str| {
        vars.iter()
            .find(|(name, _)| *name == k)
            .map(|(_, v)| OsString::from(v))
    };
    let auto_switch_on = |_: &Path| true;
    let docker_env = || false;
    let count = Arc::new(AtomicU32::new(0));
    let (counter, spawner_proc) = (Arc::clone(&count), Arc::clone(proc));
    let spawn = move |_: &RotateState, _: &Settings, _: &Path| -> Result<u32, ProfileError> {
        counter.fetch_add(1, Ordering::SeqCst);
        rotator_process(&spawner_proc, FAKE_PID);
        Ok(FAKE_PID)
    };
    let spawn: &Spawner = &spawn;
    let mut err: Vec<u8> = Vec::new();
    let _scope = crate::test_support::proc::proc_scope_at(proc);
    let outcome = check(Deps {
        env: &env,
        auto_switch_on: &auto_switch_on,
        docker_env: &docker_env,
        proc_root: proc.path(),
        exe_name: OsStr::new(EXE),
        spawn,
        home,
        euid: crate::commands::profile::auto_switch::kit::euid().max(1),
        err: &mut err,
    });
    Run {
        outcome,
        stderr: String::from_utf8(err).unwrap(),
        spawned: count.load(Ordering::SeqCst),
    }
}

const AUTOSTART_OFF: &[(&str, &str)] = &[("AMPLIHACK_ROTATE_AUTOSTART", "off")];
const AUTOSTART_ON: &[(&str, &str)] = &[("AMPLIHACK_ROTATE_AUTOSTART", "on")];
const IN_A_RECIPE_RUN: &[(&str, &str)] = &[
    ("AMPLIHACK_ROTATE_AUTOSTART", "on"),
    ("AMPLIHACK_RECIPE_RUN_ID", "run-4007"),
];

fn switched_and_replaced() -> Env {
    let e = env();
    hand_switch_onto_spare(&e);
    replace_link(&e.root, &e.rs);
    e
}

// --- (a) the switch ------------------------------------------------------------

#[cfg(target_os = "linux")]
#[test]
fn a_switch_whose_link_was_replaced_warns_with_autostart_off() {
    let e = switched_and_replaced();
    let _env = auto_switch_env();
    let proc = Arc::new(FakeProc::new());
    let r = check_with(&e.home, &proc, AUTOSTART_OFF, |d| after_switch(&e.root, d));
    assert_eq!(r.outcome, Some(Outcome::Off));
    assert_eq!(r.spawned, 0);
    assert_eq!(r.stderr, format!("warning: {}\n", needs_rotator("spare")));
}

#[cfg(target_os = "linux")]
#[test]
fn a_switch_whose_link_was_replaced_starts_a_rotator_with_autostart_on() {
    let e = switched_and_replaced();
    let _env = auto_switch_env();
    let proc = Arc::new(FakeProc::new());
    let r = check_with(&e.home, &proc, AUTOSTART_ON, |d| after_switch(&e.root, d));
    assert_eq!(r.outcome, Some(Outcome::Started(FAKE_PID)));
    assert_eq!(r.spawned, 1);
    assert!(!r.stderr.contains("renewal ahead"), "{}", r.stderr);
}

// --- (b) rotate status ---------------------------------------------------------

#[cfg(target_os = "linux")]
#[test]
fn rotate_status_says_a_replaced_link_waits_for_a_running_rotator() {
    let e = switched_and_replaced();
    let _env = auto_switch_env();
    for state in [DaemonState::Stopped, DaemonState::Stale] {
        let lines = status_lines(&e.rs, state);
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(
            lines[0].contains("waits for a running rotator")
                && lines[0].contains("'amplihack profile rotate start' starts one"),
            "{lines:?}"
        );
        assert!(
            !lines
                .iter()
                .any(|l| l.contains("put back at the next cycle")),
            "{lines:?}"
        );
        assert_eq!(lines, vec![replaced_needs_rotator("spare")]);
    }
}

#[cfg(target_os = "linux")]
#[test]
fn rotate_status_keeps_the_next_cycle_line_while_a_rotator_runs() {
    let e = switched_and_replaced();
    let _env = auto_switch_env();
    assert_eq!(
        status_lines(&e.rs, DaemonState::Running(RUNNING_PID)),
        vec![
            "credit link: spare folder holds a newer sign-in; put back at the next cycle"
                .to_string()
        ]
    );
    assert_eq!(
        replaced("spare"),
        "credit link: spare folder holds a newer sign-in; put back at the next cycle"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn rotate_status_says_a_replaced_link_waits_while_auto_switch_is_off() {
    let e = switched_and_replaced();
    let _env = auto_switch_env();
    auto_switch_off_in(&e);
    for state in [
        DaemonState::Running(RUNNING_PID),
        DaemonState::Stopped,
        DaemonState::Stale,
    ] {
        let lines = status_lines(&e.rs, state);
        assert_eq!(
            lines,
            vec![replaced_waits("spare"), auto_switch_off("spare")],
            "{state:?}"
        );
        assert!(
            !lines
                .iter()
                .any(|l| l.contains("put back at the next cycle")),
            "{lines:?}"
        );
    }
}

// --- (c) the watch's exit ------------------------------------------------------

#[cfg(target_os = "linux")]
#[test]
fn a_watch_that_exits_while_a_replaced_link_is_recorded_logs_it() {
    let e = switched_and_replaced();
    assert!(exit_line(&e.rs).is_some(), "a replaced link is recorded");
    log_on_exit(&e.rs);
    let log = fs::read_to_string(&e.rs.log).unwrap();
    assert!(log.contains("credit link: the rotator stopped"), "{log}");
}

#[test]
fn the_watch_logs_the_credit_link_after_its_loop() {
    let lp = DAEMON_RS
        .find("ctx.event = waker.wait(")
        .expect("the watch loop's wait");
    let exit = DAEMON_RS
        .find("credit_link_watch::log_on_exit(&rs)")
        .expect("the watch logs the credit link as it exits");
    assert!(exit > lp, "after the loop");
}

// --- (d) a one-shot rotate -----------------------------------------------------

fn probed(full: bool) -> Probed {
    let session = if full { 100.0 } else { 10.0 };
    let reset = Some(clock() + 86_400);
    Probed {
        reading: if full {
            Reading::Exhausted {
                session: Some(session),
                week: Some(30.0),
            }
        } else {
            Reading::Measured {
                session,
                week: 30.0,
            }
        },
        windows: Windows {
            session: Some(Win {
                used: session,
                resets_at: reset,
            }),
            week: Some(Win {
                used: 30.0,
                resets_at: reset,
            }),
            ..Windows::default()
        },
        ..Probed::platform()
    }
}

fn unreadable(_: &Path) -> Liveness {
    Liveness::Unsupported
}

/// A one-shot cycle: the live login is spent and `spare` has room, so the
/// cycle moves onto `spare` and leaves the recorded link in its folder.
fn one_shot_leaving_a_link() -> Fleet {
    let f = fleet(&[], &[]);
    let out = run_tuned(
        &f,
        reporter(),
        probed(true),
        &[("spare", probed(false))],
        &[],
        Mode::OneShot,
        &|ctx| {
            ctx.scan = unreadable;
            ctx.exchange = FakeExchange::working();
        },
    );
    assert_eq!(out, CycleOutcome::Swapped, "{}", f.log());
    assert_eq!(
        recorded(&f.e.rs),
        Some(("spare".to_string(), At::Standing)),
        "{}",
        f.log()
    );
    f
}

#[cfg(target_os = "linux")]
#[test]
fn a_one_shot_rotate_leaving_a_link_warns_when_the_gates_start_none() {
    let f = one_shot_leaving_a_link();
    let _env = auto_switch_env();
    for vars in [AUTOSTART_OFF, IN_A_RECIPE_RUN] {
        let proc = Arc::new(FakeProc::new());
        let r = check_with(&f.e.home, &proc, vars, |d| {
            after_cycle(&f.e.root, Mode::OneShot, d)
        });
        assert_eq!(r.spawned, 0, "{vars:?}");
        assert!(
            r.stderr
                .ends_with(&format!("warning: {}\n", needs_rotator("spare"))),
            "{vars:?}: {}",
            r.stderr
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_one_shot_rotate_leaving_a_link_starts_a_rotator_when_the_gates_allow() {
    let f = one_shot_leaving_a_link();
    let _env = auto_switch_env();
    let proc = Arc::new(FakeProc::new());
    let r = check_with(&f.e.home, &proc, AUTOSTART_ON, |d| {
        after_cycle(&f.e.root, Mode::OneShot, d)
    });
    assert_eq!(r.outcome, Some(Outcome::Started(FAKE_PID)));
    assert_eq!(r.spawned, 1);
    assert!(!r.stderr.contains("renewal ahead"), "{}", r.stderr);
}

#[cfg(target_os = "linux")]
#[test]
fn a_one_shot_rotate_with_a_rotator_running_starts_nothing_and_says_nothing() {
    let f = one_shot_leaving_a_link();
    let _env = auto_switch_env();
    let proc = Arc::new(FakeProc::new());
    rotator_running(&f.e, &proc);
    let r = check_with(&f.e.home, &proc, AUTOSTART_ON, |d| {
        after_cycle(&f.e.root, Mode::OneShot, d)
    });
    assert_eq!(r.outcome, None);
    assert_eq!(r.spawned, 0);
    assert_eq!(r.stderr, "");
}

#[cfg(target_os = "linux")]
#[test]
fn a_one_shot_rotate_with_auto_switch_off_names_the_setting() {
    let f = one_shot_leaving_a_link();
    let _env = auto_switch_env();
    auto_switch_off_in(&f.e);
    let proc = Arc::new(FakeProc::new());
    let r = check_with(&f.e.home, &proc, AUTOSTART_ON, |d| {
        after_cycle(&f.e.root, Mode::OneShot, d)
    });
    assert_eq!(r.outcome, Some(Outcome::Off));
    assert_eq!(r.spawned, 0);
    assert_eq!(r.stderr, format!("warning: {}\n", auto_switch_off("spare")));
}

#[cfg(target_os = "linux")]
#[test]
fn a_dry_run_checks_nothing() {
    let f = one_shot_leaving_a_link();
    let _env = auto_switch_env();
    for mode in [Mode::DryRun, Mode::Watch] {
        let proc = Arc::new(FakeProc::new());
        let r = check_with(&f.e.home, &proc, AUTOSTART_ON, |d| {
            after_cycle(&f.e.root, mode, d)
        });
        assert_eq!(r.outcome, None, "{mode:?}");
        assert_eq!(r.spawned, 0, "{mode:?}");
        assert_eq!(r.stderr, "", "{mode:?}");
    }
}

#[test]
fn a_one_shot_rotate_runs_the_check_after_its_cycle() {
    let start = MOD_RS.find("None => {").expect("the one-shot branch");
    let end = start
        + MOD_RS[start..]
            .find("Some(RotateAction::Start(")
            .expect("the next branch");
    let branch = &MOD_RS[start..end];
    let cycle = branch.find("cycle::run_cycle(").expect("the cycle");
    let check = branch
        .find("credit_link_watch::after_cycle_on_host(")
        .expect("the one-shot branch runs the credit link check");
    assert!(check > cycle, "after the cycle: {branch}");
}
