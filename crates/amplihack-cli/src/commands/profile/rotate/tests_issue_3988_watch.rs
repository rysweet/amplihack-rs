//! Issue #3988, review finding 1: the renewal ahead runs only in a running
//! rotator. A hand switch that leaves a link with no rotator running starts
//! one by the launch's autostart route, or warns on stderr when that route
//! starts none; `rotate status` says the same; a watch that exits while the
//! link stands says so in its log.
//!
//! Every test uses the swap fixture's temporary home and root, a fake
//! process table and a fake spawner whose pids are above Linux's
//! `PID_MAX_LIMIT`, so no real rotator is started or named.

use super::credit_link_watch::{
    after_switch, exit_line, log_on_exit, needs_rotator, status_line, status_lines, watch_ended,
};
use super::credit_link_words::standing;
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::{FakeExchange, Liveness};
use crate::commands::profile::rotate::autostart::{Deps, Outcome};
use crate::commands::profile::rotate::cycle::Ctx;
use crate::commands::profile::rotate::daemon::{DaemonState, Spawner};
use crate::commands::profile::rotate::ledger::RotateState;
use crate::commands::profile::rotate::settings::{self, CreditFallback, Settings};
use crate::commands::profile::rotate::switch::{Switched, switch_in};
use crate::commands::profile::rotate::tests_swap::{Env, env, n};
use crate::test_support::proc::FakeProc;
use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

const REFERENCE: &str = include_str!("../../../../../../docs/reference/profile-command.md");
const EXE: &str = "amplihack-watch-test";
/// Above `PID_MAX_LIMIT`: never a real process.
const FAKE_PID: u32 = 4_200_100;
const RUNNING_PID: u32 = 4_200_200;

/// A hand switch onto `spare`, the named fallback, with a session on its
/// folder: the move in leaves a link.
fn hand_switch_onto_spare(e: &Env) {
    let s = settings::resolve(&super::super::TuneFlags::default(), None, &|_| None).unwrap();
    let mut ctx = Ctx::new(e.store.clone(), e.home.clone(), s);
    ctx.settings.credit_fallback = CreditFallback::named(&n("spare"));
    ctx.scan = |_| Liveness::Known(BTreeSet::from(["spare".to_string()]));
    ctx.exchange = FakeExchange::working();
    match switch_in(ctx, &n("spare")) {
        Ok(Ok(Switched::Moved { .. })) => {}
        other => panic!("the switch did not move: {other:?}"),
    }
    assert_eq!(standing(&e.rs).as_deref(), Some("spare"), "a link stands");
}

/// A rotator process in `proc`, as `state_at` checks it.
fn rotator_process(proc: &FakeProc, pid: u32) {
    let exe = format!("/usr/bin/{EXE}");
    proc.process(pid)
        .cmdline(&[&exe, "profile", "rotate", "watch", "--spawned"]);
}

struct Run {
    outcome: Option<Outcome>,
    stderr: String,
    spawned: u32,
}

/// `after_switch` with the autostart variable set to `autostart`, auto-switch
/// on, and a fake spawner that records a rotator in `proc`.
fn after(e: &Env, proc: &Arc<FakeProc>, autostart: &'static str) -> Run {
    let env = move |k: &str| (k == "AMPLIHACK_ROTATE_AUTOSTART").then(|| OsString::from(autostart));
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
    let outcome = after_switch(
        &e.root,
        Deps {
            env: &env,
            auto_switch_on: &auto_switch_on,
            docker_env: &docker_env,
            proc_root: proc.path(),
            exe_name: OsStr::new(EXE),
            spawn,
            home: &e.home,
            euid: crate::commands::profile::auto_switch::kit::euid().max(1),
            err: &mut err,
        },
    );
    Run {
        outcome,
        stderr: String::from_utf8(err).unwrap(),
        spawned: count.load(Ordering::SeqCst),
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_hand_switch_leaving_a_link_with_autostart_on_starts_the_rotator() {
    let e = env();
    hand_switch_onto_spare(&e);
    let proc = Arc::new(FakeProc::new());
    let r = after(&e, &proc, "on");
    assert_eq!(r.outcome, Some(Outcome::Started(FAKE_PID)));
    assert_eq!(r.spawned, 1, "started by the launch's route");
    assert!(
        r.stderr.contains("started Claude login rotator"),
        "{}",
        r.stderr
    );
    assert!(!r.stderr.contains("renewal ahead"), "{}", r.stderr);
}

#[cfg(target_os = "linux")]
#[test]
fn a_hand_switch_leaving_a_link_with_autostart_off_warns_on_stderr() {
    let e = env();
    hand_switch_onto_spare(&e);
    let proc = Arc::new(FakeProc::new());
    let r = after(&e, &proc, "off");
    assert_eq!(r.outcome, Some(Outcome::Off));
    assert_eq!(r.spawned, 0, "autostart off starts nothing");
    assert_eq!(r.stderr, format!("warning: {}\n", needs_rotator("spare")));
}

#[cfg(target_os = "linux")]
#[test]
fn a_hand_switch_leaving_a_link_with_a_rotator_running_starts_nothing_and_says_nothing() {
    let e = env();
    hand_switch_onto_spare(&e);
    let proc = Arc::new(FakeProc::new());
    e.rs.ensure().unwrap();
    fs::write(&e.rs.pid, format!("{RUNNING_PID}\n")).unwrap();
    rotator_process(&proc, RUNNING_PID);
    for autostart in ["on", "off"] {
        let r = after(&e, &proc, autostart);
        assert_eq!(r.outcome, None);
        assert_eq!(r.spawned, 0);
        assert_eq!(r.stderr, "");
    }
}

#[test]
fn with_no_link_a_switch_starts_nothing_and_says_nothing() {
    let e = env();
    let proc = Arc::new(FakeProc::new());
    for autostart in ["on", "off"] {
        let r = after(&e, &proc, autostart);
        assert_eq!(r.outcome, None);
        assert_eq!(r.spawned, 0);
        assert_eq!(r.stderr, "");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn rotate_status_says_a_standing_link_needs_a_running_rotator() {
    let e = env();
    assert_eq!(status_line(&e.rs, DaemonState::Stopped), None, "no link");
    hand_switch_onto_spare(&e);
    assert_eq!(
        status_line(&e.rs, DaemonState::Stopped),
        Some(needs_rotator("spare"))
    );
    assert_eq!(
        status_line(&e.rs, DaemonState::Stale),
        Some(needs_rotator("spare"))
    );
    assert_eq!(status_line(&e.rs, DaemonState::Running(RUNNING_PID)), None);
}

#[cfg(target_os = "linux")]
#[test]
fn a_watch_that_exits_while_the_link_stands_says_so_in_its_log() {
    let e = env();
    log_on_exit(&e.rs);
    let before = fs::read_to_string(&e.rs.log).unwrap_or_default();
    assert!(!before.contains("credit link:"), "no link, no line");
    hand_switch_onto_spare(&e);
    assert_eq!(exit_line(&e.rs), Some(watch_ended("spare")));
    log_on_exit(&e.rs);
    let log = fs::read_to_string(&e.rs.log).unwrap();
    assert!(log.contains(&watch_ended("spare")), "{log}");
}

#[test]
fn the_rotator_lines_are_in_the_reference_word_for_word() {
    for line in [needs_rotator("<name>"), watch_ended("<name>")] {
        assert!(
            REFERENCE.contains(&line),
            "missing from the reference: {line}"
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
fn rotate_status_prints_the_rotator_line_after_the_credit_link_line() {
    let e = env();
    assert!(status_lines(&e.rs, DaemonState::Stopped).is_empty());
    hand_switch_onto_spare(&e);
    assert_eq!(
        status_lines(&e.rs, DaemonState::Stopped),
        vec![
            super::credit_link_words::linked("spare"),
            needs_rotator("spare")
        ]
    );
    assert_eq!(
        status_lines(&e.rs, DaemonState::Running(RUNNING_PID)),
        vec![super::credit_link_words::linked("spare")]
    );
}
