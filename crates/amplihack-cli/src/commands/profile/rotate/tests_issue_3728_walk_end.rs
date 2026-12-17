//! Issue #3728: what a watch cycle decides on after its walk of the
//! candidates has ended early, through the real watch cycle and the
//! harness of `tests_issue_3728_walk.rs` (its parent module).
//!
//! - Point 12: a move onto a credit login the walk did not read is made only
//!   on a read of that login in the cycle (`fresh_credit.rs`). The live step
//!   reaches such a move after the walk, on the live credit login's
//!   projected session. Issue #3962: a read that answers HTTP 429 no longer
//!   ends the walk, so the walk reads the credit login itself.
//! - The second event in the walk's own order: a login whose stated reset
//!   has passed is read first and answers HTTP 429. Issue #3962: the walk
//!   reads on, so the other logins are read, each once.
//!
//! The tests assert on read and call counts, the outcome, the swap reason,
//! which login is live and the login or reason a log line names. None
//! compares a whole sentence.

use super::*;
use crate::commands::profile::rotate::ledger::SPEND_LIMIT;

/// `work` and `damson` are credit logins of tier 1.
fn credit(f: &Fleet) {
    f.mark_overflow("work");
    f.mark_overflow("damson");
}

/// The credit login `work` is live at `live_session` percent. The credit
/// login `damson` is carried on a kept reading at `kept` percent of its
/// session, taken two minutes ago, and is now at 95%, above `--session-at`
/// (85%).
fn credit_carried_at(c: &mut Ctx, t: i64, live_session: f64, kept: f64) {
    set("work", rd(t, live_session, 20.0));
    keep(c, "damson", rd(t - 120, kept, 30.0), t - 120);
    set("damson", rd(t, 95.0, 30.0));
}

/// [`credit_carried_at`] with `damson` kept at 20%, below `--session-at`.
fn credit_carried(c: &mut Ctx, t: i64, live_session: f64) {
    credit_carried_at(c, t, live_session, 20.0);
}

/// Point 12, with issue #3962: `work` is at or past its session threshold,
/// and the plan login `spare`, with no kept reading, answers HTTP 429. The
/// walk reads on and reads `damson`, whose kept reading showed 20% and
/// whose read shows 95%, above `--session-at`, so no move is made onto it.
/// `work` has no block, so it can still run, at 100% of its session too: a
/// full window is not a limit on a credit login. The cycle stays on credits
/// with no call, and records it as a stay on overflow.
#[test]
fn after_a_refused_read_the_walk_reads_the_credit_login_and_the_cycle_stays() {
    for live_session in [90.0, 100.0] {
        let f = fleet(&["damson"], &[]);
        private_run(&f, |t| {
            let mut c = watch(&f);
            credit(&f);
            credit_carried(&mut c, t, live_session);
            refuse("spare");
            let outcome = cycle(&mut c, t, Mode::Watch);
            let log = f.log();
            assert_ne!(outcome, CycleOutcome::Swapped, "{live_session}: {log}");
            assert!(f.live_is("work"), "{live_session}: {log}");
            assert!(swaps().is_empty(), "damson read full: {log}");
            assert_eq!((reads("work"), reads("spare"), reads("damson")), (1, 1, 1));
            assert!(calls().is_empty(), "no call before a move that is not made");
            assert_eq!(recorded_tag(&f).as_deref(), Some("on"), "{live_session}");
        });
    }
}

/// The test call of [`call`], except that the call on the live login, which
/// checks whether its block has ended, is declined, so the block holds.
pub(super) fn call_blocked_live(
    c: &Ctx,
    who: &ProfileName,
    live: bool,
    timeout: Duration,
) -> CallAnswer {
    if live {
        return CallAnswer::Declined;
    }
    call(c, who, live, timeout)
}

/// Issue #3734, with the live credit login blocked by a recorded spend
/// limit, so it cannot still run. Issue #3962: after `spare`'s 429 the walk
/// reads on and reads `damson`, at 95%. The move stands on that read, not on
/// its kept reading: the call before the move is accepted, and the cycle
/// moves, confirmed, as the last resort above `--session-at`, whatever the
/// kept reading showed.
#[test]
fn with_the_live_credit_login_blocked_a_refused_cycle_moves_onto_the_credit_login_it_read() {
    for kept in [20.0, 90.0] {
        let f = fleet(&["damson"], &[]);
        private_run(&f, |t| {
            let mut c = watch(&f);
            c.call_check = Some(call_blocked_live);
            // `spare` answers HTTP 429, so no plan reset is known; the move
            // off a blocked credit login then needs this setting.
            c.settings.overflow_unknown_reset = true;
            credit(&f);
            f.block("work", SPEND_LIMIT, t + 4 * 3600);
            credit_carried_at(&mut c, t, 50.0, kept);
            refuse("spare");
            let outcome = cycle(&mut c, t, Mode::Watch);
            let log = f.log();
            assert_eq!(outcome, CycleOutcome::Swapped, "{kept}: {log}");
            assert!(f.live_is("damson"), "{kept}: {log}");
            assert_eq!(swaps(), [Reason::OverflowIn], "{kept}: the walk's decision");
            assert_eq!((reads("work"), reads("spare"), reads("damson")), (1, 1, 1));
            assert_eq!(calls(), ["damson"], "the call before the move (#3627)");
            let swap = lines_with(&log, "swap work->damson");
            assert_eq!(swap.len(), 1, "{log}");
            assert!(!swap[0].contains(" unconfirmed"), "{kept}: {log}");
            let last_resort = swap[0].contains("credit target at or above --session-at");
            assert!(last_resort, "{kept}: {log}");
        });
    }
}

/// Point 12, the live step's route: `work` reads 40% and then 70% one
/// interval later, so its session is projected to reach `--session-at`.
/// The walk decides a stay, the live step decides an `overflow-in` move onto
/// the carried `damson`, and the gate reads `damson` before it. The cycle
/// does not move onto it.
#[test]
fn a_projected_move_off_a_credit_login_reads_the_credit_target_first() {
    let f = fleet(&["damson"], &[]);
    private_run(&f, |t0| {
        let mut c = watch(&f);
        credit(&f);
        set("work", rd(t0, 40.0, 20.0));
        set("spare", rd(t0, 96.0, 30.0));
        assert_eq!(cycle(&mut c, t0, Mode::Watch), CycleOutcome::Stayed);
        assert_eq!(reads("damson"), 0, "a stay below the thresholds");
        let t1 = t0 + 60;
        credit_carried(&mut c, t1, 70.0);
        let outcome = cycle(&mut c, t1, Mode::Watch);
        assert_ne!(outcome, CycleOutcome::Swapped);
        assert!(f.live_is("work"), "{outcome:?}");
        assert!(swaps().is_empty(), "the walk decided to stay");
        assert_eq!((reads("work"), reads("spare")), (2, 1));
        assert_eq!(reads("damson"), 1, "read once, by the gate");
        assert!(calls().is_empty(), "no call before a move that is not made");
    });
}

/// Point 12, the live step's route with the credit login still below the
/// line when the gate reads it: no read of the cycle answers HTTP 429, the
/// gate reads `damson` at 30%, and the cycle moves onto it on that read, on
/// its call.
#[test]
fn a_projected_move_onto_a_credit_login_read_below_the_line_by_the_gate_is_made() {
    let f = fleet(&["damson"], &[]);
    private_run(&f, |t0| {
        let mut c = watch(&f);
        credit(&f);
        set("work", rd(t0, 40.0, 20.0));
        set("spare", rd(t0, 96.0, 30.0));
        assert_eq!(cycle(&mut c, t0, Mode::Watch), CycleOutcome::Stayed);
        let t1 = t0 + 60;
        credit_carried(&mut c, t1, 70.0);
        set("damson", rd(t1, 30.0, 30.0));
        let outcome = cycle(&mut c, t1, Mode::Watch);
        let log = f.log();
        assert_eq!(outcome, CycleOutcome::Swapped, "{log}");
        assert!(f.live_is("damson"), "{log}");
        assert_eq!(reads("damson"), 1, "read once, by the gate");
        assert_eq!(calls(), ["damson"], "the call before the move (#3627)");
    });
}

/// The second event in the walk's own order. `aspen`'s kept reading states
/// a session reset that has passed, so it is read first, and its read
/// answers HTTP 429. Issue #3962: the walk reads on, and `alder`, `birch` and
/// `spare` answer 429 as well, each read once. The cycle decides to leave
/// overflow for `alder` on its kept reading. Issue #3848: a target is taken
/// only on a read made for the swap, so the cycle stays on the overflow
/// login, with no test call.
#[test]
fn a_refused_first_read_does_not_leave_overflow_on_a_kept_reading() {
    let f = fleet(&["alder", "aspen", "birch"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        second_event(&f, &mut c, t);
        keep(&mut c, "aspen", rd(t - 4_000, 100.0, 30.0), t - 4_000);
        refuse("aspen");
        assert_ne!(cycle(&mut c, t, Mode::Watch), CycleOutcome::Swapped);
        assert!(f.live_is("work"));
        // The decision chose `alder`; the gate rejected it.
        assert_eq!(swaps().last(), Some(&Reason::OverflowOut));
        assert!(calls().is_empty(), "{:?}", calls());
        assert_eq!((reads("work"), reads("aspen"), reads("alder")), (1, 1, 1));
        assert_eq!((reads("birch"), reads("spare")), (1, 1));
    });
}
