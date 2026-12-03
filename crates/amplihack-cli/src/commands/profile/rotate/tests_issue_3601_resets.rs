//! Passed-reset recovery with unavailable credit, using private logins,
//! stand-in readings and session observations. The cycle performs real
//! swaps and ledger writes. No host session or login is read.

use super::*;
use crate::commands::profile::auto_switch::kit::Liveness;
use std::path::Path;

fn occupied_credit(_: &Path) -> Liveness {
    Liveness::Known(["credit".to_string()].into())
}

fn exhausted_table(p6: Probed) -> Vec<(&'static str, Probed)> {
    vec![
        ("p2", still_full()),
        ("p3", still_full()),
        ("p4", still_full()),
        ("p6", p6),
        ("credit", credit()),
    ]
}

fn occupied_cycle(f: &Fleet, table: &[(&str, Probed)], fresh: Probed) -> CycleOutcome {
    READS.with(|r| r.borrow_mut().clear());
    FRESH.with(|g| *g.borrow_mut() = vec![("p6".to_string(), fresh)]);
    run_tuned(f, settings(), live(), table, &[], Mode::Watch, &|ctx| {
        ctx.scan = occupied_credit;
        ctx.reread = Some(reader);
    })
}

fn assert_live_block(f: &Fleet) {
    let ledger = f.e.rs.load_ledger().unwrap().unwrap();
    assert_eq!(ledger.overflow_blocked["work"].until, clock() + DAY);
}

#[test]
fn a_passed_reset_recovers_capacity_with_credit_occupied_and_live_spend_blocked() {
    let f = issue_fleet(&[]);
    f.block("work", "spend_limit", clock() + DAY);
    let out = occupied_cycle(&f, &exhausted_table(passed()), roomy());
    let log = f.log();
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("p6"), "{log}");
    assert_eq!(reads(), vec!["p6".to_string()], "{log}");
    assert_ne!(tag(&f).as_deref(), Some("in"), "{log}");
    assert_live_block(&f);
}

#[test]
fn occupied_credit_without_a_passed_reset_preserves_the_live_login_and_block() {
    let f = issue_fleet(&[]);
    f.block("work", "spend_limit", clock() + DAY);
    let out = occupied_cycle(&f, &exhausted_table(still_full()), roomy());
    let log = f.log();
    assert_eq!(out, CycleOutcome::Alerted, "{log}");
    assert!(f.live_is("work"), "{log}");
    assert!(reads().is_empty(), "{log}");
    assert_ne!(tag(&f).as_deref(), Some("in"), "{log}");
    assert_live_block(&f);
}

#[test]
fn a_failed_reread_with_occupied_credit_does_not_create_capacity() {
    let f = issue_fleet(&[]);
    f.block("work", "spend_limit", clock() + DAY);
    let out = occupied_cycle(&f, &exhausted_table(passed()), Probed::failed());
    let log = f.log();
    assert_eq!(out, CycleOutcome::Alerted, "{log}");
    assert!(f.live_is("work"), "{log}");
    assert_eq!(reads(), vec!["p6".to_string()], "{log}");
    assert_live_block(&f);
}

#[test]
fn an_above_threshold_fallback_remains_available_after_rereading_with_occupied_credit() {
    let f = issue_fleet(&[]);
    f.block("work", "spend_limit", clock() + DAY);
    let out = occupied_cycle(&f, &issue_table(), still_full());
    let log = f.log();
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("p2"), "{log}");
    assert_eq!(reads(), vec!["p6".to_string(), "p2".to_string()], "{log}");
    assert_ne!(tag(&f).as_deref(), Some("in"), "{log}");
    assert_live_block(&f);
}

#[test]
fn off_blocked_credit_without_another_credit_a_passed_reset_recovers_plan_capacity() {
    let f = fleet(&["p2", "p3", "p4", "p6"], &[]);
    f.mark_overflow("work");
    f.block("work", "spend_limit", clock() + DAY);
    let out = cycle(&f, &exhausted_table(passed()), &[("p6", roomy())]);
    let log = f.log();
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("p6"), "{log}");
    assert_eq!(reads(), vec!["p6".to_string()], "{log}");
    assert_eq!(tag(&f).as_deref(), Some("out"), "{log}");
    assert_live_block(&f);
}
