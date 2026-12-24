//! Issue #3987, review finding 7: the hook on its own, with the live login's
//! read failed. A plan login whose own read failed in the cycle counts as no
//! room only while the live login has evidence that it has none
//! (`credit_fallback_hook::plan_room`, `live_none`). Without that evidence
//! the live login's room is unknown and the fallback is not taken; with it,
//! a plan login the cycle did not read keeps the fallback out as before.

use super::super::decide::target::LiveRoom;
use super::super::decide::{Decision, Measured, Probed, Reason};
use super::super::settings::CreditFallback;
use super::super::settings::credit_fallback_hook::{Cycle, Read, apply};
use super::super::settings::live_no_room::Evidence;
use super::super::tests_issue_1804_cycle::{WORK, n};
use super::tests_issue_3867_cycle::{RESERVE, SPARE, spent};
use crate::commands::profile::auto_switch::kit::now;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::reporter;
use amplihack_utils::limit_model::LimitModel;

/// The hook's decision for an alerting cycle on `work`, whose read failed,
/// with `evidence` of no room and `spare` read as `spare_read`.
fn decide(evidence: Option<Evidence>, spare_read: Read) -> Decision {
    let mut s = reporter();
    s.credit_fallback = CreditFallback::of(RESERVE);
    let measured = [
        Measured::new(n(SPARE), &Probed::failed()),
        Measured::new(n(RESERVE), &spent()),
    ];
    let read = |who: &ProfileName| match who.as_str() {
        SPARE => spare_read,
        _ => Read::Now,
    };
    let live = n(WORK);
    let cy = Cycle {
        live: Some(&live),
        live_marked: false,
        live_room: LiveRoom::Failed,
        live_evidence: evidence,
        live_spend_limit: false,
        live_ended: false,
        unread: &[],
        skips: &[],
        measured: &measured,
        ahead: &Default::default(),
        overflow: &|_| false,
        limited: &Default::default(),
        kept_out: &|_| false,
        read: &read,
        now: now(),
    };
    let mut decision = Decision::Alert;
    apply(&mut decision, &s, &cy);
    decision
}

fn onto_fallback() -> Decision {
    Decision::Swap {
        to: n(RESERVE),
        reason: Reason::CreditFallback,
    }
}

/// With a standing Fable record on the live login, `spare`'s failed read
/// does not keep the fallback out, and the hook takes it.
#[test]
fn with_evidence_a_plan_login_whose_read_failed_does_not_hold_the_fallback() {
    let evidence = Evidence::Limit(LimitModel::Fable, now() + 3 * 86_400);
    assert_eq!(decide(Some(evidence), Read::Failed), onto_fallback());
}

/// The other direction: with no evidence on the live login, the same
/// failed read leaves the fallback untaken; with evidence, a plan login the
/// cycle did not read still holds it back.
#[test]
fn without_evidence_or_without_a_read_the_fallback_is_not_taken() {
    assert_eq!(decide(None, Read::Failed), Decision::Alert);
    let evidence = Evidence::Limit(LimitModel::Fable, now() + 3 * 86_400);
    assert_eq!(decide(Some(evidence), Read::Not), Decision::Alert);
}
