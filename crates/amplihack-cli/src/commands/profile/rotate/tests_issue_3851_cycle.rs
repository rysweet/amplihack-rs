//! Issue #3851: the swap record says when the rotator's own cycle moved the
//! live login to or from a credit login, so the `move-resume` hook acts on
//! that move as on a move between plan logins.
//!
//! The real `run_cycle` runs on the #1804 credit fixture (a private HOME
//! and profile root under the test's temporary folder), with the stand-in
//! usage sources of the #3504 and #3777 cycle tests. No login is read, no
//! `claude` starts and no request is made.

use super::super::cycle::CycleOutcome;
use super::super::tests_issue_1804_cycle::n;
use super::super::tests_issue_1804_cycle::{CREDITS, WORK};
use super::tests_issue_3504_cycle::{
    TIER1, live_login, run, spend_limit_event, swapped_earlier, tier1_full, tier1_full_alone,
    tier1_live,
};
use super::tests_issue_3777_cycle::{at, cycle, fleet, full, private_env, swap_record};
use crate::test_support::env_lock;

/// The two move fields of the record the cycle wrote: plan, credit.
fn moved_as(f: &super::super::tests_issue_1804_cycle::Fx) -> (bool, bool) {
    let r = swap_record(f);
    (r.rotator_plan_move, r.rotator_credit_move)
}

#[test]
fn a_rotator_move_from_a_plan_login_onto_a_credit_login_is_a_credit_move() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = fleet(&format!("{CREDITS}:1,api-key"));
    let _env = private_env(&f, &c);
    let target = live_login(&f, CREDITS);
    let others = vec![(n(WORK), full()), (n(CREDITS), at(0.0, 10.0))];
    assert_eq!(cycle(&f, &mut c, full(), others), CycleOutcome::Swapped);
    assert_eq!(f.home_login(), target, "the credit login is live");
    assert_eq!(moved_as(&f), (false, true));
}

#[test]
fn a_rotator_move_from_a_credit_login_to_another_is_a_credit_move() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = tier1_live(&format!("{TIER1}:1,{CREDITS}:2"));
    let tier2 = live_login(&f, CREDITS);
    let (got, log) = run(&f, &mut c, tier1_full);
    assert_eq!(got, CycleOutcome::Swapped, "{log:?}");
    assert_eq!(f.home_login(), tier2, "tier 2 is live: {log:?}");
    assert_eq!(moved_as(&f), (false, true));
}

#[test]
fn a_rotator_move_from_a_credit_login_back_to_a_plan_login_is_a_credit_move() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = tier1_live(&format!("{TIER1}:1"));
    spend_limit_event(&f, TIER1);
    let work = live_login(&f, WORK);
    c.reread = Some(|_, _, _| (super::tests_issue_3504_cycle::plan_out(), None));
    swapped_earlier(&f);
    let (got, log) = run(&f, &mut c, tier1_full_alone);
    assert_eq!(got, CycleOutcome::Swapped, "{log:?}");
    assert_eq!(f.home_login(), work, "the plan login is live: {log:?}");
    assert_eq!(moved_as(&f), (false, true));
}

#[test]
fn a_rotator_move_between_plan_logins_stays_a_plan_move() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = fleet("api-key");
    let _env = private_env(&f, &c);
    let others = vec![(n(WORK), full()), (n(CREDITS), at(10.0, 10.0))];
    assert_eq!(cycle(&f, &mut c, full(), others), CycleOutcome::Swapped);
    assert_eq!(moved_as(&f), (true, false));
}
