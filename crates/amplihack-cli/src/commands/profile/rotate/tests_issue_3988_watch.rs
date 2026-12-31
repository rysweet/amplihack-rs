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
    after_switch, auto_switch_off, exit_line, log_on_exit, needs_rotator, status_line,
    status_lines, watch_ended,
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
pub(super) const EXE: &str = "amplihack-watch-test";
/// Above `PID_MAX_LIMIT`: never a real process.
pub(super) const FAKE_PID: u32 = 4_200_100;
pub(super) const RUNNING_PID: u32 = 4_200_200;

/// A hand switch onto `spare`, the named fallback, with a session on its
/// folder: the move in leaves a link.
pub(super) fn hand_switch_onto_spare(e: &Env) {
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
pub(super) fn rotator_process(proc: &FakeProc, pid: u32) {
    let exe = format!("/usr/bin/{EXE}");
    proc.process(pid)
        .cmdline(&[&exe, "profile", "rotate", "watch", "--spawned"]);
}

/// Auto-switch turned off by its settings file under `e.root`, so a watch
/// there is paused and runs no cycle, and so no renewal ahead.
pub(super) fn auto_switch_off_in(e: &Env) {
    use std::os::unix::fs::PermissionsExt;
    let path = e.root.join(".auto-switch");
    fs::write(&path, "enabled=off\nthreshold=90\nexclude=\n").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    assert!(
        crate::commands::profile::rotate::exhausted::paused(&e.root),
        "the fixture's auto-switch is off"
    );
}

/// A rotator process recorded under `e` and present in `proc`.
pub(super) fn rotator_running(e: &Env, proc: &FakeProc) {
    e.rs.ensure().unwrap();
    fs::write(&e.rs.pid, format!("{RUNNING_PID}\n")).unwrap();
    rotator_process(proc, RUNNING_PID);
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
    rotator_running(&e, &proc);
    for autostart in ["on", "off"] {
        let r = after(&e, &proc, autostart);
        assert_eq!(r.outcome, None);
        assert_eq!(r.spawned, 0);
        assert_eq!(r.stderr, "");
    }
}

/// A watch with auto-switch off runs no cycle, so a live rotator process
/// does not renew the link: the switch says so and starts nothing.
#[cfg(target_os = "linux")]
#[test]
fn a_hand_switch_leaving_a_link_with_auto_switch_off_and_a_paused_rotator_warns() {
    let e = env();
    hand_switch_onto_spare(&e);
    auto_switch_off_in(&e);
    let proc = Arc::new(FakeProc::new());
    rotator_running(&e, &proc);
    for autostart in ["on", "off"] {
        let r = after(&e, &proc, autostart);
        assert_eq!(r.outcome, Some(Outcome::Running));
        assert_eq!(r.spawned, 0);
        assert_eq!(r.stderr, format!("warning: {}\n", auto_switch_off("spare")));
    }
}

/// With auto-switch off and no rotator, `rotate start` would start one just
/// as idle, so the warning names the auto-switch setting instead.
#[cfg(target_os = "linux")]
#[test]
fn a_hand_switch_leaving_a_link_with_auto_switch_off_and_no_rotator_names_the_setting() {
    let e = env();
    hand_switch_onto_spare(&e);
    auto_switch_off_in(&e);
    let proc = Arc::new(FakeProc::new());
    for autostart in ["on", "off"] {
        let r = after(&e, &proc, autostart);
        assert_eq!(r.outcome, Some(Outcome::Off));
        assert_eq!(r.spawned, 0, "an idle rotator renews nothing");
        assert_eq!(r.stderr, format!("warning: {}\n", auto_switch_off("spare")));
        assert!(!r.stderr.contains("rotate start"), "{}", r.stderr);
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
fn rotate_status_says_auto_switch_off_leaves_the_link_unrenewed_even_with_a_rotator_running() {
    let e = env();
    auto_switch_off_in(&e);
    assert_eq!(
        status_line(&e.rs, DaemonState::Running(RUNNING_PID)),
        None,
        "no link"
    );
    hand_switch_onto_spare(&e);
    for state in [
        DaemonState::Running(RUNNING_PID),
        DaemonState::Stopped,
        DaemonState::Stale,
    ] {
        assert_eq!(status_line(&e.rs, state), Some(auto_switch_off("spare")));
    }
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
fn docs_the_rotator_lines_are_in_the_reference_word_for_word() {
    for line in [
        needs_rotator("<name>"),
        auto_switch_off("<name>"),
        watch_ended("<name>"),
    ] {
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
