//! Issue #3728: what a watch cycle decides on after its walk of the
//! candidates has ended early, through the real watch cycle and the
//! harness of `tests_issue_3728_walk.rs` (its parent module).
//!
//! - Point 12: a move onto a credit login the walk did not read is made only
//!   on a read of that login in the cycle (`fresh_credit.rs`). Two routes
//!   reach such a move: the walk returns it after a read answers HTTP 429,
//!   and the live step decides it after the walk, on the live credit login's
//!   projected session. Issue #3734: after a read of the cycle answered HTTP
//!   429 no such read is made, and the call before the move decides.
//! - The second event in the walk's own order: a login whose stated reset
//!   has passed is read first and answers HTTP 429, so the login with the
//!   most room is carried. Issue #3734: the move to it rests on the reading
//!   the cycle holds, with no further read or test call.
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
/// gate does not read `damson`. It has no reading for the rest of the cycle,
/// as a credit login whose read failed (issue #3778), and the call before
/// the move decides: here it is accepted and the cycle moves.
#[test]
fn after_a_refused_read_a_carried_credit_login_is_not_read_and_its_call_decides() {
    let f = fleet(&["damson"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        credit(&f);
        credit_carried(&mut c, t, 90.0);
        refuse("spare");
        let outcome = cycle(&mut c, t, Mode::Watch);
        assert_eq!(outcome, CycleOutcome::Swapped);
        assert!(f.live_is("damson"), "{outcome:?}");
        assert_eq!(swaps(), [Reason::OverflowIn], "the walk's decision");
        assert_eq!((reads("work"), reads("spare"), reads("damson")), (1, 1, 0));
        assert_eq!(calls(), ["damson"], "the call before the move (#3627)");
        let log = f.log();
        assert!(!lines_with(&log, "reread: damson").is_empty(), "{log}");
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

/// Point 12, with the credit login still below the line when the gate reads
/// it: the cycle moves onto `damson` on that read.
#[test]
fn a_credit_login_read_below_the_line_by_the_gate_is_moved_onto() {
    let f = fleet(&["damson"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        credit(&f);
        credit_carried(&mut c, t, 90.0);
        set("damson", rd(t, 30.0, 30.0));
        refuse("spare");
        assert_eq!(cycle(&mut c, t, Mode::Watch), CycleOutcome::Swapped);
        assert!(f.live_is("damson"));
        // Issue #3734: `spare`'s 429 ends the cycle's reads.
        assert_eq!(reads("damson"), 0);
        assert_eq!(calls(), ["damson"], "the call before the move (#3627)");
    });
}

/// The second event in the walk's own order. `aspen`'s kept reading states
/// a session reset that has passed, so it is read first, and its read
/// answers HTTP 429, which ends the walk. `alder` and `birch` are carried on
/// their kept readings, taken after their windows' resets. The cycle
/// decides to leave overflow for `alder`. Issue #3734: after the 429 the
/// gate reads nothing and makes no test call; it takes `alder` on the
/// reading the cycle holds, so the cycle moves to `alder` with reason
/// `overflow-out`. The `wake:` line names the HTTP 429 that ended the walk.
#[test]
fn a_refused_first_read_leaves_overflow_on_the_kept_reading_with_no_read() {
    let f = fleet(&["alder", "aspen", "birch"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        second_event(&f, &mut c, t);
        keep(&mut c, "aspen", rd(t - 4_000, 100.0, 30.0), t - 4_000);
        refuse("aspen");
        assert_eq!(cycle(&mut c, t, Mode::Watch), CycleOutcome::Swapped);
        assert!(f.live_is("alder"));
        assert_eq!(swaps().last(), Some(&Reason::OverflowOut));
        assert!(calls().is_empty(), "{:?}", calls());
        assert_eq!((reads("work"), reads("aspen"), reads("alder")), (1, 1, 0));
        assert_eq!((reads("birch"), reads("spare")), (0, 0));
        let log = f.log();
        let wake = lines_with(&log, "wake: read");
        assert!(wake.iter().all(|l| l.contains("HTTP 429")), "{log}");
        assert_eq!(wake.len(), 1, "{log}");
    });
}
