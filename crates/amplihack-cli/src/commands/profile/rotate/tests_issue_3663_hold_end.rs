//! Issue #3663: the hold-end cause shares damp's hold rule and records no
//! step cause when a reading's high-use evidence also stands behind the
//! swap. Issue #3728, point 13: a failed-probe swap inside the hold records
//! the failed probe as what ended it.

use super::{Facts, HoldEnd, cause as hold_cause};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::damp::FAILED_PROBE_LIMIT;
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::reporter;
use crate::commands::profile::rotate::decide::{Decision, Reading, Reason};
use crate::commands::profile::rotate::ledger::RotateLedger;
use crate::commands::profile::rotate::spend_blocks::{CREDIT_LIMIT, OverflowBlock, SESSION_LIMIT};

const NOW: i64 = 1_800_000_000;
const UNTIL: i64 = NOW + 3600;

fn ledger(kind: &str) -> RotateLedger {
    let mut l = RotateLedger::default();
    l.overflow_blocked.insert(
        "work".into(),
        OverflowBlock {
            model: None,
            at: NOW - 60,
            until: UNTIL,
            reason: "step".into(),
            kind: Some(kind.into()),
        },
    );
    l
}

fn swap_for(reason: Reason) -> Decision {
    Decision::Swap {
        to: ProfileName::parse("aa").unwrap(),
        reason,
    }
}

fn swap() -> Decision {
    swap_for(Reason::Threshold)
}

fn cause(l: &RotateLedger, failed: u32, swapped_at: i64, evidence: bool) -> Option<HoldEnd> {
    cause_of(l, failed, swapped_at, evidence, &swap())
}

fn cause_of(
    l: &RotateLedger,
    failed: u32,
    swapped_at: i64,
    evidence: bool,
    decision: &Decision,
) -> Option<HoldEnd> {
    let live = ProfileName::parse("work").unwrap();
    let f = Facts {
        ledger: Some(l),
        live: Some(&live),
        probe: &Reading::Failed,
        failed,
        swapped_at: Some(swapped_at),
        now: NOW,
        evidence,
    };
    hold_cause(&f, decision, &reporter())
}

#[test]
fn a_session_block_inside_the_hold_is_the_cause() {
    let got = cause(&ledger(SESSION_LIMIT), FAILED_PROBE_LIMIT, NOW - 600, false);
    let want = HoldEnd::StepLimit {
        kind: SESSION_LIMIT,
        until: UNTIL,
    };
    assert_eq!(got, Some(want));
}

#[test]
fn high_use_evidence_records_no_cause() {
    let got = cause(&ledger(SESSION_LIMIT), FAILED_PROBE_LIMIT, NOW - 600, true);
    assert_eq!(got, None);
}

#[test]
fn no_cause_where_damp_would_not_hold() {
    let l = ledger(SESSION_LIMIT);
    let hold = i64::try_from(reporter().hold).unwrap();
    assert_eq!(cause(&l, FAILED_PROBE_LIMIT - 1, NOW - 600, false), None);
    assert_eq!(cause(&l, FAILED_PROBE_LIMIT, NOW - hold, false), None);
}

#[test]
fn a_credit_block_records_no_cause() {
    let got = cause(&ledger(CREDIT_LIMIT), FAILED_PROBE_LIMIT, NOW - 600, false);
    assert_eq!(got, None);
}

/// Issue #3728, point 13: the failed-probe swap inside the hold records the
/// failed probe, with or without high-use evidence; outside the hold, or
/// below the failure count, it records nothing.
#[test]
fn a_failed_probe_swap_inside_the_hold_records_the_failed_probe() {
    let l = RotateLedger::default();
    let d = swap_for(Reason::FailedProbe);
    let want = Some(HoldEnd::ProbeFailed {
        count: FAILED_PROBE_LIMIT,
    });
    for evidence in [false, true] {
        let got = cause_of(&l, FAILED_PROBE_LIMIT, NOW - 600, evidence, &d);
        assert_eq!(got, want, "evidence={evidence}");
    }
    let hold = i64::try_from(reporter().hold).unwrap();
    assert_eq!(
        cause_of(&l, FAILED_PROBE_LIMIT, NOW - hold, false, &d),
        None
    );
    assert_eq!(
        cause_of(&l, FAILED_PROBE_LIMIT - 1, NOW - 600, false, &d),
        None
    );
}
