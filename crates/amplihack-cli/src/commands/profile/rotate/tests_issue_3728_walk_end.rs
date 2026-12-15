//! Issue #3728: what a watch cycle decides on after its walk of the
//! candidates has ended early, through the real watch cycle and the
//! harness of `tests_issue_3728_walk.rs` (its parent module).
//!
//! - Point 12: a move onto a credit login the walk did not read is made only
//!   on a read of that login in the cycle (`fresh_credit.rs`). Two routes
//!   reach such a move: the walk returns it after a read answers HTTP 429,
//!   and the live step decides it after the walk, on the live credit login's
//!   projected session. Issue #3734: after a read of the cycle answered HTTP
//!   429 no such read is made. While the live login can still run the cycle
//!   stays; when it cannot, the move stands on the login's kept reading and
//!   the call before the move decides.
//! - The second event in the walk's own order: a login whose stated reset
//!   has passed is read first and answers HTTP 429, so the login with the
//!   most room is carried, and the move to it rests on the freshness gate's
//!   one test call. Issue #3734: after the 429 the gate does not read it.
//!
//! The tests assert on read and call counts, the outcome, the swap reason,
//! which login is live and the login or reason a log line names. None
//! compares a whole sentence.

use super::*;

/// `work` and `damson` are credit logins of tier 1.
fn credit(f: &Fleet) {
    f.mark_overflow("work");
    f.mark_overflow("damson");
}

/// The credit login `work` is live at `live_session` percent. The credit
/// login `damson` is carried on a kept reading at 20% taken two minutes ago,
/// and is now at 95%, above `--session-at` (85%).
fn credit_carried(c: &mut Ctx, t: i64, live_session: f64) {
    set("work", rd(t, live_session, 20.0));
    keep(c, "damson", rd(t - 120, 20.0, 30.0), t - 120);
    set("damson", rd(t, 95.0, 30.0));
}

/// Point 12, the walk's route: `work` is at its session threshold, and the
/// plan login `spare`, with no kept reading, answers HTTP 429, which ends the
/// walk with an `overflow-in` move onto `damson`, which it did not read.
/// Issue #3734: after the 429 the cycle makes no further usage read, so the
/// gate does not read `damson`, and `work` can still run, so the cycle stays
/// with no call. A later cycle that can read `damson` makes the move.
#[test]
fn after_a_refused_read_a_carried_credit_login_is_not_read_and_the_cycle_stays() {
    let f = fleet(&["damson"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        credit(&f);
        credit_carried(&mut c, t, 90.0);
        refuse("spare");
        let outcome = cycle(&mut c, t, Mode::Watch);
        assert_ne!(outcome, CycleOutcome::Swapped);
        assert!(f.live_is("work"), "{outcome:?}");
        assert_eq!(swaps(), [Reason::OverflowIn], "the walk's decision");
        assert_eq!((reads("work"), reads("spare"), reads("damson")), (1, 1, 0));
        assert!(calls().is_empty(), "no call before a move that is not made");
        let log = f.log();
        assert!(!lines_with(&log, "reread: damson").is_empty(), "{log}");
    });
}

/// Issue #3734, with the live login spent: `work` reads 100% of its
/// session, so it cannot still run. After `spare`'s 429 the gate does not
/// read `damson`; the move stands on its kept reading, below `--session-at`,
/// and the call before the move is accepted, so the cycle moves.
#[test]
fn with_the_live_login_spent_a_refused_cycle_moves_onto_the_kept_reading_on_its_call() {
    let f = fleet(&["damson"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        credit(&f);
        credit_carried(&mut c, t, 100.0);
        refuse("spare");
        let outcome = cycle(&mut c, t, Mode::Watch);
        let log = f.log();
        assert_eq!(outcome, CycleOutcome::Swapped, "{log}");
        assert!(f.live_is("damson"), "{log}");
        assert_eq!(swaps(), [Reason::OverflowIn]);
        assert_eq!((reads("work"), reads("spare"), reads("damson")), (1, 1, 0));
        assert_eq!(calls(), ["damson"], "the call before the move (#3627)");
    });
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

/// The second event in the walk's own order. `aspen`'s kept reading states
/// a session reset that has passed, so it is read first, and its read
/// answers HTTP 429, which ends the walk. `alder` and `birch` are carried on
/// their kept readings, taken after their windows' resets. The cycle
/// decides to leave overflow for `alder`. Issue #3734: after the 429 the
/// gate does not read `alder`; its one test call on it is accepted, so the
/// cycle moves to `alder` with reason `overflow-out`. The `wake:` line names
/// the HTTP 429 that ended the walk.
#[test]
fn a_refused_first_read_leaves_overflow_on_the_gate_test_call() {
    let f = fleet(&["alder", "aspen", "birch"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        second_event(&f, &mut c, t);
        keep(&mut c, "aspen", rd(t - 4_000, 100.0, 30.0), t - 4_000);
        refuse("aspen");
        assert_eq!(cycle(&mut c, t, Mode::Watch), CycleOutcome::Swapped);
        assert!(f.live_is("alder"));
        assert_eq!(swaps().last(), Some(&Reason::OverflowOut));
        assert_eq!(calls(), ["alder"], "the gate's one test call");
        assert_eq!((reads("work"), reads("aspen"), reads("alder")), (1, 1, 0));
        assert_eq!((reads("birch"), reads("spare")), (0, 0));
        let log = f.log();
        let wake = lines_with(&log, "wake: read");
        assert!(wake.iter().all(|l| l.contains("HTTP 429")), "{log}");
        assert_eq!(wake.len(), 1, "{log}");
    });
}
