//! Issue #3702, fault 2: a step's limit record wakes the rotator at once,
//! and its block names the window that is full.
//!
//! On 7 December a plan login's session was full and the step's message was
//! Claude Code's spend message, which ends with the session window's reset.
//! The block was recorded as a spend limit. These tests read such messages
//! with the real reader (`limit_patterns`), write the block with the real
//! step writer (`step_block::note_window_block`) on a private profile root
//! in a temporary folder, and wait with the rotator's real `Waker` on an
//! interval of an hour. No login, rotator or usage request is used, and no
//! test sleeps. They assert on the ledger's block kind and the wake reason,
//! never on a line's wording. Wired from `tests.rs`.

use super::daemon::wake::Waker;
use super::ledger::{RotateLedger, RotateState};
use super::log::wake_msg::Reason;
use super::spend_blocks::{SESSION_LIMIT, WEEK_LIMIT};
use super::step_block::note_window_block;
use crate::commands::profile::auto_switch::config::{self, ReadMode};
use crate::commands::profile::auto_switch::kit::now;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::overflow::OverflowEntry;
use crate::commands::recipe::run::limit_patterns::{LimitKind, limit_message, spend_window};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

const SPEND: &str = "You've hit your org's monthly spend limit \u{b7} run /usage-credits to raise it, or visit claude.ai/admin-settings/usage";
const SPEND_SESSION: &str = "You've hit your org's monthly spend limit \u{b7} run /usage-credits to raise it, or visit claude.ai/admin-settings/usage \u{b7} your session limit resets 6:20am (UTC)";
const SPEND_WEEKLY: &str = "You've hit your org's monthly spend limit \u{b7} run /usage-credits to raise it, or visit claude.ai/admin-settings/usage \u{b7} your weekly limit resets Dec 14, 5pm (UTC)";
const SESSION: &str = "You've hit your session limit \u{b7} resets 6:20am (UTC)";

fn n(s: &str) -> ProfileName {
    ProfileName::parse(s).unwrap()
}

/// A private profile root with an empty ledger, `work` live, and `credit`
/// marked in `overflow=`.
fn root() -> (tempfile::TempDir, RotateState) {
    let tmp = tempfile::tempdir().unwrap();
    fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let rs = RotateState::new(tmp.path());
    rs.ensure().unwrap();
    let ledger = RotateLedger {
        live: Some("work".into()),
        ..RotateLedger::default()
    };
    rs.save_ledger(&ledger).unwrap();
    config::update(tmp.path(), ReadMode::Editable, |c| {
        c.overflow.push(OverflowEntry::new(n("credit"), 1));
        Ok(())
    })
    .unwrap();
    (tmp, rs)
}

/// What the step reads from `line`: the kind, and the window its reset is.
fn read(line: &str) -> (LimitKind, Option<LimitKind>) {
    let m = limit_message(line.as_bytes(), b"", now()).expect("a limit message");
    (m.kind, spend_window(line.as_bytes(), b""))
}

/// The kind recorded on `who`'s block, if any.
fn block_kind(rs: &RotateState, who: &str) -> Option<String> {
    let l = rs.load_ledger().unwrap().unwrap();
    l.overflow_blocked.get(who).and_then(|b| b.kind.clone())
}

/// Writes the step's block for `line` on `who`, as `auto_switch::rerun`
/// does, ending an hour from now.
fn step_limit(rs: &RotateState, who: &str, line: &str) {
    let (kind, window) = read(line);
    let at = now();
    note_window_block(&rs.root, &n(who), at, Some(at + 3_600), kind, window);
}

#[test]
fn a_spend_message_states_the_window_whose_reset_it_names() {
    assert_eq!(
        read(SPEND_SESSION),
        (LimitKind::Spend, Some(LimitKind::Session))
    );
    assert_eq!(
        read(SPEND_WEEKLY),
        (LimitKind::Spend, Some(LimitKind::Weekly))
    );
    assert_eq!(read(SPEND), (LimitKind::Spend, None));
    // A message that is not a spend limit already names its window.
    assert_eq!(read(SESSION), (LimitKind::Session, None));
}

#[test]
fn a_plan_logins_spend_message_with_a_session_reset_blocks_the_session() {
    let (_t, rs) = root();
    step_limit(&rs, "work", SPEND_SESSION);
    assert_eq!(block_kind(&rs, "work").as_deref(), Some(SESSION_LIMIT));
    step_limit(&rs, "other", SPEND_WEEKLY);
    assert_eq!(block_kind(&rs, "other").as_deref(), Some(WEEK_LIMIT));
}

#[test]
fn a_spend_message_that_names_no_window_stays_a_spend_limit() {
    let (_t, rs) = root();
    step_limit(&rs, "work", SPEND);
    let l = rs.load_ledger().unwrap().unwrap();
    let b = l.overflow_blocked.get("work").expect("a block");
    assert_ne!(b.kind.as_deref(), Some(SESSION_LIMIT));
    assert_ne!(b.kind.as_deref(), Some(WEEK_LIMIT));
}

/// Issue #3627: a credit login's spend limit is its own, whatever window
/// the message also names.
#[test]
fn a_credit_logins_spend_message_stays_a_spend_limit() {
    let (_t, rs) = root();
    step_limit(&rs, "credit", SPEND_SESSION);
    let l = rs.load_ledger().unwrap().unwrap();
    let b = l.overflow_blocked.get("credit").expect("a block");
    assert_ne!(b.kind.as_deref(), Some(SESSION_LIMIT));
}

/// The wake is immediate: a block recorded after the rotator armed its
/// waker ends the wait as a ledger wake, though `--interval` is an hour.
#[test]
fn a_ledger_limit_record_wakes_the_rotator_without_waiting_for_the_interval() {
    let (_t, rs) = root();
    let stop = Arc::new(AtomicBool::new(false));
    let mut waker = Waker::arm(&rs, &stop);
    step_limit(&rs, "work", SPEND_SESSION);
    // An interval wake would return `Reason::Interval` after an hour.
    assert_eq!(waker.wait(&rs, 3_600, &stop), Reason::Ledger);
    assert_eq!(block_kind(&rs, "work").as_deref(), Some(SESSION_LIMIT));
}
