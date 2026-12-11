//! Issue #3763: three paths left from #3760. Wired from `tests.rs`.
//!
//! 1. A `$HOME/.claude` step whose running rotator's root has no readable
//!    record of the live login stores no block, and does not fall back to a
//!    stale login recorded under its own root.
//! 2. The lines a step writes when it has no login or no kind to block, or
//!    a limit on one model with no login, stay off the rotate log, however
//!    many steps write them.
//! 3. A ledger removed between the step's existence check and its lock is
//!    left alone, with one stderr line and nothing in the rotate log.
//!
//! The setup is #3755's: the #1804 fixture under a private HOME, a stand-in
//! rotator read through `override_proc_root`, and a second profile root for
//! the step. No login is read, no `claude` starts and no request is made.
//! The tests count lines and read the ledger; they pin no wording.

use super::super::ledger::{RotateLedger, RotateState};
use super::super::step_block::{
    BEFORE_STORE, note_limit_block, note_model_no_login, note_no_kind, note_no_login,
    note_window_block,
};
use super::super::tests_issue_1804_cycle::{Fx, WORK, n};
use super::tests_issue_3504_cycle::{TIER1, listed, tier1_live};
use super::tests_issue_3755_block::{DAY, host, private_env, stderr_of, step};
use crate::commands::agent::procfs::override_proc_root;
use crate::commands::profile::attempt::Output;
use crate::commands::profile::auto_switch::kit::now;
use crate::commands::recipe::run::limit_patterns::LimitKind;
use crate::test_support::env_lock;
use amplihack_utils::limit_model::LimitModel;
use amplihack_utils::rotator_status::swap_record::{SWAP_FILE, rotate_dir};
use std::fs;
use std::io::Write;

/// The rotate log's size in bytes and its line count.
fn log_size(f: &Fx) -> (u64, usize) {
    let text = fs::read_to_string(&f.rs.log).unwrap_or_default();
    (text.len() as u64, text.lines().count())
}

/// Makes sure the rotate log has at least one line, so "unchanged" is
/// measured against a log that exists.
fn seed_log(f: &Fx) {
    if log_size(f).1 == 0 {
        let mut log = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&f.rs.log)
            .unwrap();
        writeln!(log, "0 seeded").unwrap();
    }
}

#[test]
fn a_split_root_with_no_live_record_blocks_no_stale_login() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, c, s) = host();
    let _env = private_env(&c.home, &f.root);
    let _proc = override_proc_root(&s.proc);
    // The running rotator's root keeps its ledger but no record of the
    // live login.
    let mut l = f.rs.load_ledger().unwrap().unwrap();
    l.live = None;
    l.last_cycle = None;
    f.rs.save_ledger(&l).unwrap();
    let _ = fs::remove_file(rotate_dir(&f.root).join(SWAP_FILE));
    // The step's own root records `work` as live: a stale record.
    let step_rs = RotateState::new(&s.step_root);
    step_rs.ensure().unwrap();
    step_rs
        .save_ledger(&RotateLedger {
            live: Some(WORK.into()),
            ..RotateLedger::default()
        })
        .unwrap();
    let step_ledger = fs::read(&step_rs.ledger).unwrap();
    let w = step(&s.step_root, &c.home);
    let root = w.ledger_root().expect("a ledger root");
    assert_eq!(root, f.root, "the step follows the running rotator");
    let at = now();
    let refused = w.refused_profile(None);
    // The supervisor's arms: a block only for a login to name.
    let lines = stderr_of(|| match &refused {
        Some(Ok(login)) => {
            note_window_block(&root, login, at, Some(at + 3 * DAY), LimitKind::Spend, None)
        }
        Some(Err(_)) => panic!("no login to name is expected, got {refused:?}"),
        None => note_no_login(LimitKind::Spend),
    });
    assert_eq!(refused, None, "no login is named for the block");
    assert_eq!(listed(&f, WORK), None, "the stale login is not blocked");
    let l = f.rs.load_ledger().unwrap().unwrap();
    assert!(l.overflow_blocked.is_empty(), "{:?}", l.overflow_blocked);
    assert_eq!(
        fs::read(&step_rs.ledger).unwrap(),
        step_ledger,
        "the step's own ledger is left as it was"
    );
    assert_eq!(lines.len(), 1, "{lines:?}");
}

#[test]
fn steps_with_no_login_or_no_kind_add_nothing_to_the_rotate_log() {
    const STEPS: usize = 6;
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, c) = tier1_live(&format!("{TIER1}:1"));
    let _env = private_env(&c.home, &f.root);
    seed_log(&f);
    let before = log_size(&f);
    let lines = stderr_of(|| {
        for i in 0..STEPS {
            if i % 2 == 0 {
                note_no_login(LimitKind::Spend);
            } else {
                note_no_kind();
            }
        }
    });
    assert_eq!(log_size(&f), before, "the rotate log is unchanged");
    assert_eq!(lines.len(), STEPS, "{lines:?}");
    let l = f.rs.load_ledger().unwrap().unwrap();
    assert!(l.overflow_blocked.is_empty(), "{:?}", l.overflow_blocked);
}

/// A split root with no live record routes a limit on one model to
/// `note_model_no_login` (the `(None, Some(model))` arm), which must not fill
/// the rotate log either.
#[test]
fn model_limits_with_no_login_add_nothing_to_the_rotate_log() {
    const STEPS: usize = 4;
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, c) = tier1_live(&format!("{TIER1}:1"));
    let _env = private_env(&c.home, &f.root);
    seed_log(&f);
    let before = log_size(&f);
    let lines = stderr_of(|| {
        for _ in 0..STEPS {
            note_model_no_login(LimitModel::Fable);
        }
    });
    assert_eq!(log_size(&f), before, "the rotate log is unchanged");
    assert_eq!(lines.len(), STEPS, "{lines:?}");
    let l = f.rs.load_ledger().unwrap().unwrap();
    assert!(l.overflow_blocked.is_empty(), "{:?}", l.overflow_blocked);
    assert!(l.model_limits.is_empty(), "{:?}", l.model_limits);
}

/// Clears [`BEFORE_STORE`] when dropped, so a failing test leaves no hook
/// for the next one on this thread.
struct Hook;

impl Hook {
    fn set(f: fn(&RotateState)) -> Self {
        BEFORE_STORE.with(|h| h.set(Some(f)));
        Hook
    }
}

impl Drop for Hook {
    fn drop(&mut self) {
        BEFORE_STORE.with(|h| h.set(None));
    }
}

#[test]
fn a_ledger_removed_before_the_lock_is_not_recreated() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, c) = tier1_live(&format!("{TIER1}:1"));
    let _env = private_env(&c.home, &f.root);
    seed_log(&f);
    let before = log_size(&f);
    let _hook = Hook::set(|rs| fs::remove_file(&rs.ledger).unwrap());
    let at = now();
    let lines = stderr_of(|| {
        note_limit_block(&f.root, &n(WORK), at, Some(at + DAY), LimitKind::Spend);
    });
    assert!(!f.rs.ledger.exists(), "no ledger is created");
    assert_eq!(listed(&f, WORK), None, "nothing is blocked");
    assert_eq!(log_size(&f), before, "the rotate log is unchanged");
    assert_eq!(lines.len(), 1, "{lines:?}");
}

/// The output `issue_3763_rerun_notes` uses for a limit whose kind is not
/// read: a usage limit, with no block value.
#[test]
fn a_quota_error_is_a_usage_limit_with_no_kind() {
    let lim = Output::failed_with("Error: quota exceeded\n")
        .usage_limited(now())
        .expect("read as a usage limit");
    assert_eq!(lim.block, None, "no kind is read");
}
