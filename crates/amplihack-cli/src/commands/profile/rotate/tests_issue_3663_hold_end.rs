//! Issue #3663: the hold-end cause shares damp's hold rule. Issue #3728,
//! point 13: a failed-probe swap inside the hold records the failed probe
//! as what ended it. Issue #3997: no other cause is recorded.

use super::{Facts, HoldEnd, cause as hold_cause};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::damp::FAILED_PROBE_LIMIT;
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::reporter;
use crate::commands::profile::rotate::decide::{Decision, Reading, Reason};

const NOW: i64 = 1_800_000_000;

fn swap_for(reason: Reason) -> Decision {
    Decision::Swap {
        to: ProfileName::parse("aa").unwrap(),
        reason,
    }
}

fn cause_of(failed: u32, swapped_at: i64, decision: &Decision) -> Option<HoldEnd> {
    let f = Facts {
        probe: &Reading::Failed,
        failed,
        swapped_at: Some(swapped_at),
        now: NOW,
    };
    hold_cause(&f, decision, &reporter())
}

/// Issue #3728, point 13: the failed-probe swap inside the hold records the
/// failed probe; outside the hold, or below the failure count, it records
/// nothing.
#[test]
fn a_failed_probe_swap_inside_the_hold_records_the_failed_probe() {
    let d = swap_for(Reason::FailedProbe);
    let want = Some(HoldEnd::ProbeFailed {
        count: FAILED_PROBE_LIMIT,
    });
    assert_eq!(cause_of(FAILED_PROBE_LIMIT, NOW - 600, &d), want);
    let hold = i64::try_from(reporter().hold).unwrap();
    assert_eq!(cause_of(FAILED_PROBE_LIMIT, NOW - hold, &d), None);
    assert_eq!(cause_of(FAILED_PROBE_LIMIT - 1, NOW - 600, &d), None);
}

#[test]
fn any_other_swap_inside_the_hold_records_no_cause() {
    let d = swap_for(Reason::Threshold);
    assert_eq!(cause_of(FAILED_PROBE_LIMIT, NOW - 600, &d), None);
}
