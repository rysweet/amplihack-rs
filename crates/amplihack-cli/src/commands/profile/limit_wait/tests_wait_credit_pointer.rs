//! Issue #3733: a step on `$HOME/.claude` already in a usage-limit wait on
//! the spent login when the rotator points new launches at an in-use credit
//! login ends that wait `credit pointer`, and its retry resolves the launch
//! again, so it runs on the credit login. Driven by `tests_wait.rs`'s
//! `Fake`. The anchor rule ([`pointed_since`]) is tested here too, and a
//! real rotate cycle feeds the real `Watch` in
//! `rotate/tests_issue_3733_cycle.rs`.
//!
//! Wired from `limit_wait/mod.rs` with
//! `#[cfg(test)] mod tests_wait_credit_pointer;`.

use super::ProfileName;
use super::plan::Bound;
use super::pointed_since;
use super::tests_wait::{Fake, capacity_plan_in, login_change_plan, open_capacity_plan};
use super::wait::{End, wait};

/// A capacity wait for the week window, days from its reset: the rotator's
/// pointing cycle writes the pointer, and the wait ends at that write. The
/// retry it earns says *try now*.
#[test]
fn a_week_wait_ends_when_the_rotator_points_at_the_credit_login() {
    let mut f = Fake::new();
    f.pointed_from = Some(300);
    let plan = capacity_plan_in(5 * 86_400, Bound::ResetMargin);
    assert_eq!(wait(&plan, &mut f), End::CreditPointer);
    assert_eq!(f.elapsed(), 300, "at the write, not at the reset");
    assert!(End::CreditPointer.said_try_now());
    assert_ne!(End::CreditPointer.as_str(), End::LoginChanged.as_str());
}

/// A wait with no deadline ends on it too, as does a login-change wait (a
/// spend block on the live login is one case the rotator points for).
#[test]
fn open_and_login_change_waits_end_on_the_pointer() {
    for plan in [open_capacity_plan(), login_change_plan()] {
        let mut f = Fake::new();
        f.pointed_from = Some(60);
        f.parent_gone_from = Some(86_400);
        assert_eq!(wait(&plan, &mut f), End::CreditPointer);
        assert_eq!(f.elapsed(), 60);
    }
}

/// With no pointer the wait goes on: the rotator's writes that keep the
/// login spent end nothing.
#[test]
fn without_a_pointer_the_wait_goes_on() {
    let mut f = Fake::new();
    f.writes = vec![60, 3_600];
    f.parent_gone_from = Some(7_200);
    assert_eq!(wait(&open_capacity_plan(), &mut f), End::SessionEnded);
    assert_eq!(f.pointer_probes, vec![0, 60, 3_600]);
}

/// A swap in the same write names the end `login changed`: the retry runs
/// on the login now live, and the swap ends the pointer anyway.
#[test]
fn a_login_change_in_the_same_write_names_the_end() {
    let mut f = Fake::new();
    f.prints = vec![(0, Some(1)), (90, Some(2))];
    f.pointed_from = Some(90);
    assert_eq!(wait(&login_change_plan(), &mut f), End::LoginChanged);
}

/// A change to a full login, seen in the same pass, would end the wait with
/// no retry; the pointer comes first, so the step moves to the credit login.
#[test]
fn the_pointer_comes_before_a_change_to_a_full_login() {
    let mut f = Fake::new();
    f.prints = vec![(0, Some(1)), (90, Some(2))];
    f.change_room_from = None;
    f.full_from = Some(90);
    f.pointed_from = Some(90);
    assert_eq!(wait(&open_capacity_plan(), &mut f), End::CreditPointer);
}

fn n(s: &str) -> ProfileName {
    ProfileName::parse(s).unwrap()
}

/// The anchor: a pointer that appears, or names another login, counts; the
/// pointer the attempt's own launch resolved does not, so an attempt that
/// met a limit on the credit login is not sent back to it; and no pointer
/// is no change.
#[test]
fn only_a_pointer_the_attempt_did_not_see_counts() {
    assert!(pointed_since(&None, Some(n("credit-a"))));
    assert!(pointed_since(&Some(n("credit-a")), Some(n("credit-b"))));
    assert!(!pointed_since(&Some(n("credit-a")), Some(n("credit-a"))));
    assert!(!pointed_since(&Some(n("credit-a")), None));
    assert!(!pointed_since(&None, None));
}
