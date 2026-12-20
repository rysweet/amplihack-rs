//! Issue #3757: a wait for a full login that kept the deadline of the wait it
//! replaced ends there `inherited deadline`, not `reset reached`.
//!
//! Two layers are pinned here: which plans `plan::after_full_login` marks
//! inherited, and how `wait::wait` ends such a plan at its deadline, on the
//! fake `WaitDeps` of `tests_wait`.
//!
//! Wired from `limit_wait/mod.rs` with
//! `#[cfg(test)] mod tests_inherited_deadline;`.

use super::plan::{Bound, after_full_login, plan_capacity, plan_login_change};
use super::tests_wait::{Fake, T0, plan_in};
use super::wait::{End, wait};

// --- which plans are marked -------------------------------------------------

#[test]
fn a_kept_deadline_is_inherited() {
    let old = plan_in(3600, Bound::ResetMargin);
    let kept = after_full_login(old);
    assert_eq!(kept.until, old.until);
    assert!(kept.is_inherited());
}

#[test]
fn a_plan_built_from_an_inherited_plan_stays_inherited() {
    let first = after_full_login(plan_in(3600, Bound::ResetMargin));
    assert!(first.is_inherited());
    let second = after_full_login(first);
    assert_eq!(second.until, first.until);
    assert!(second.is_inherited());
}

#[test]
fn a_login_change_plan_is_unchanged_and_not_inherited() {
    let change = plan_login_change();
    let after = after_full_login(change);
    assert_eq!(after, change);
    assert!(!after.is_inherited());
}

#[test]
fn a_plan_with_no_deadline_on_either_side_is_not_inherited() {
    let open = plan_capacity(T0, None);
    let after = after_full_login(open);
    assert_eq!(after.until, None);
    assert!(!after.is_inherited());
}

// --- how the wait ends ------------------------------------------------------

#[test]
fn an_inherited_plan_ends_inherited_deadline_at_its_deadline() {
    let plan = after_full_login(plan_in(900, Bound::ResetMargin));
    let mut f = Fake::new();
    let end = wait(&plan, &mut f);
    assert_eq!((end, f.elapsed()), (End::InheritedDeadline, 900));
}

#[test]
fn a_plan_that_is_not_inherited_still_ends_reset_reached() {
    let mut f = Fake::new();
    let end = wait(&plan_in(900, Bound::ResetMargin), &mut f);
    assert_eq!((end, f.elapsed()), (End::ResetReached, 900));
}

#[test]
fn the_inherited_token_is_distinct_and_claims_nothing() {
    let others = [
        End::ResetReached,
        End::LoginChanged,
        End::RotatorCapacity,
        End::OtherCapacity,
        End::RecordEnded,
        End::LoginFull,
        End::CreditPointer,
        End::SessionEnded,
        End::Signal(libc::SIGTERM),
    ];
    let token = End::InheritedDeadline.as_str();
    assert_eq!(token, "inherited deadline");
    for other in others {
        assert_ne!(token, other.as_str(), "{other:?}");
    }
    assert!(!End::InheritedDeadline.said_try_now());
}
