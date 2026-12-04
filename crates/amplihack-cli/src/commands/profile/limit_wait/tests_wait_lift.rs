//! Issue #3627: a credit login's spend-limit wait, a login-change wait,
//! also ends when the block on that login is lifted after a call on it is
//! accepted (`WaitDeps::block_lifted`). Driven by `tests_wait.rs`'s `Fake`.
//! What counts as a lift, read from the rotate ledger, is in
//! `tests_credit_block.rs`.
//!
//! Wired from `limit_wait/mod.rs` with `#[cfg(test)] mod tests_wait_lift;`.

use super::tests_wait::{Fake, login_change_plan};
use super::wait::{End, wait};

/// The rotator stays on the credit login, a later call on it is accepted and
/// the block ends: the wait ends at that write, and the retry it earns says
/// *try now*.
#[test]
fn a_lifted_block_ends_a_credit_logins_spend_wait_at_the_rotators_write() {
    let mut f = Fake::new();
    f.lifted_from = Some(240);
    f.parent_gone_from = Some(10_000);
    assert_eq!(wait(&login_change_plan(), &mut f), End::BlockLifted);
    assert_eq!(f.elapsed(), 240, "at the write, not later");
    assert!(End::BlockLifted.said_try_now());
    assert_eq!(End::BlockLifted.as_str(), "block lifted");
}

/// The block is read as the wait begins and after each write, and at no
/// other time: the progress wakes read nothing.
#[test]
fn the_block_is_read_once_per_write() {
    let mut f = Fake::new();
    f.writes = vec![30, 200];
    f.parent_gone_from = Some(400);
    assert_eq!(wait(&login_change_plan(), &mut f), End::SessionEnded);
    assert_eq!(f.lift_probes, vec![0, 30, 200]);
}

/// A swap and a lift in the same write: the login changed, and that names
/// the end, because the retry runs on the login now live.
#[test]
fn a_login_change_in_the_same_write_names_the_end() {
    let mut f = Fake::new();
    f.prints = vec![(0, Some(1)), (90, Some(2))];
    f.lifted_from = Some(90);
    assert_eq!(wait(&login_change_plan(), &mut f), End::LoginChanged);
    assert_eq!(f.elapsed(), 90);
}

/// With nothing lifted, the wait goes on: a block that still stands, or one
/// that ran out at its own end, ends nothing (`tests_credit_block.rs`), and
/// the wait has no deadline.
#[test]
fn a_wait_whose_block_is_not_lifted_goes_on() {
    let mut f = Fake::new();
    f.writes = vec![60, 3_600, 86_400];
    f.parent_gone_from = Some(172_800);
    assert_eq!(wait(&login_change_plan(), &mut f), End::SessionEnded);
    assert_eq!(f.elapsed(), 172_800);
}
