//! Issue #3885, review round 6: a login the rotator would leave again for
//! the same model stays a target where the login above the ceiling cannot be
//! taken in the same cycle, and a named model's later reset hides no session
//! reset that has passed and ends no wait.
//!
//! The tests run the real watch cycle through the harness of
//! `tests_issue_3728_walk.rs` (the parent module), with the helpers of the
//! earlier #3885 tests. They assert on the outcome: which login is live, the
//! decisions, the reads and the test calls.

use super::model_week_counted::{fable, fable_record, swaps_to, watch_3885};
use super::model_week_round5::session_reset;
use super::*;

/// Round 6's ruling 3, beside the A, B, C case of round 5: the live login,
/// `aspen` (a standing Fable record, session and all-models room) and the
/// marked credit login are in one organisation. `birch`, at 97% of its
/// all-models week under `--week-at 98 --target-week-max 95`, is in another.
/// Session pressure alone may not cross, so the first cycle cannot take
/// `birch`, and `aspen` stays a target. On `aspen` the counted Fable week
/// may cross, and the second cycle moves to `birch`. No move onto the credit
/// login and no test call.
#[test]
fn a_login_left_again_for_the_model_is_taken_where_the_one_above_cannot_be() {
    let one = ["work", "spare", "aspen", "damson"].map(|n| (n, "org-a"));
    let orgs = [&one[..], &[("birch", "org-b")]].concat();
    let f = fleet(&["aspen", "birch", "damson"], &orgs);
    private_run(&f, |t| {
        f.mark_overflow("damson");
        fable_record(&f, "aspen", t);
        let mut c = watch_3885(&f, false);
        c.settings.target_week_max = 95;
        set("work", fable(t, 96.0, 50.0, None));
        set("aspen", fable(t, 0.0, 20.0, Some(100.0)));
        set("birch", fable(t, 0.0, 97.0, Some(40.0)));
        set("spare", fable(t, 100.0, 100.0, Some(100.0)));
        set("damson", fable(t, 0.0, 10.0, None));
        let first = cycle(&mut c, t, Mode::Watch);
        let log = f.log();
        assert_eq!(first, CycleOutcome::Swapped, "{log}");
        assert!(f.live_is("aspen"), "{log}");
        let second = cycle(&mut c, t + 60, Mode::Watch);
        let log = f.log();
        assert_eq!(second, CycleOutcome::Swapped, "{log}");
        assert!(f.live_is("birch"), "{log}");
        assert_eq!(swaps_to("damson"), 0, "{log}");
        assert!(calls().is_empty(), "{log}");
    });
}

/// Round 6's ruling 1, round 4's unknown test for the live login: its
/// session is at 100% with a reset ten minutes past, and its named Fable
/// week is spent until two days from now. On its session and all-models week
/// its room is not known now, so the cycle makes no move onto the credit
/// login, though every other plan login is full for three days.
#[test]
fn a_live_session_reset_that_passed_is_unknown_beside_a_named_reset_ahead() {
    let f = fleet(&["damson"], &[]);
    private_run(&f, |t| {
        f.mark_overflow("damson");
        let mut c = watch_3885(&f, false);
        let work = fable(t, 100.0, 50.0, Some(100.0));
        set("work", session_reset(work, t - 600));
        set("spare", fable(t, 0.0, 100.0, None));
        set("damson", fable(t, 0.0, 10.0, None));
        cycle(&mut c, t, Mode::Watch);
        let log = f.log();
        assert!(f.live_is("work"), "{log}");
        assert_eq!(swaps_to("damson"), 0, "{log}");
        assert!(calls().is_empty(), "{log}");
    });
}

/// Round 6's ruling 2, the stored reading: `aspen` reads its session at 100%
/// with a reset ten minutes past, all-models room and its Fable week spent
/// until two days from now. The live login's session resets in three hours,
/// past `--overflow-wait 1800`, and a credit login is marked. `aspen` is
/// unknown, is read again, and holds the move onto the credit login.
#[test]
fn a_named_reset_hides_no_passed_session_reset_of_another_plan_login() {
    let f = fleet(&["aspen", "damson"], &[]);
    private_run(&f, |t| {
        f.mark_overflow("damson");
        let mut c = watch_3885(&f, false);
        c.settings.overflow_wait = 1800;
        let work = fable(t, 100.0, 50.0, None);
        set("work", session_reset(work, t + 3 * 3600));
        let aspen = fable(t, 100.0, 20.0, Some(100.0));
        set("aspen", session_reset(aspen, t - 600));
        set("spare", fable(t, 100.0, 100.0, Some(100.0)));
        set("damson", fable(t, 0.0, 10.0, None));
        cycle(&mut c, t, Mode::Watch);
        let log = f.log();
        assert!(f.live_is("work"), "{log}");
        assert_eq!(swaps_to("damson"), 0, "{log}");
        assert_eq!(reads("aspen"), 2, "{log}");
        let unknown = unknown();
        assert!(unknown.contains(&name("aspen")), "{unknown:?}: {log}");
        assert!(calls().is_empty(), "{log}");
    });
}

/// The read of the case below: the session has reset and the Fable week is
/// still spent.
fn after_the_reset(_: &Ctx, who: &ProfileName, _: Duration) -> (Probed, Option<ProbeLabel>) {
    assert_eq!(who, &name("aspen"));
    (fable(clock(), 10.0, 20.0, Some(100.0)), None)
}

/// The same stored reading, where the second read shows that the session
/// has reset: `aspen` has session and all-models room, so the cycle takes it
/// ahead of the credit login, its named Fable week spent or not.
#[test]
fn a_plan_login_read_again_with_its_named_week_spent_is_taken_before_credits() {
    let f = fleet(&["aspen", "damson"], &[]);
    private_run(&f, |t| {
        f.mark_overflow("damson");
        let mut c = watch_3885(&f, false);
        c.reread = Some(after_the_reset);
        let work = fable(t, 100.0, 50.0, None);
        set("work", session_reset(work, t + 3 * 3600));
        let aspen = fable(t, 100.0, 20.0, Some(100.0));
        set("aspen", session_reset(aspen, t - 600));
        set("spare", fable(t, 100.0, 100.0, Some(100.0)));
        set("damson", fable(t, 0.0, 10.0, None));
        let outcome = cycle(&mut c, t, Mode::Watch);
        let log = f.log();
        assert_eq!(outcome, CycleOutcome::Swapped, "{log}");
        assert!(f.live_is("aspen"), "{log}");
        assert_eq!(swaps_to("damson"), 0, "{log}");
        assert!(calls().is_empty(), "{log}");
    });
}

/// Round 6's ruling 2, the wait off a blocked credit login: the live credit
/// login has a block and its plan windows are full, and another is marked. `aspen` has its session at 100%
/// and its Fable week spent until two days from now; `spare` is full with no
/// known reset. Whether `aspen`'s session reset is ten minutes ahead, within
/// `--overflow-wait 1800`, or ten minutes past, which leaves no plan reset
/// known, the wait holds, and the named reset does not end it: no move onto
/// the next credit login.
#[test]
fn a_named_reset_does_not_end_the_wait_off_a_blocked_credit_login() {
    for reset in [600, -600] {
        let f = fleet(&["aspen", "damson"], &[]);
        private_run(&f, |t| {
            f.mark_overflow("work");
            f.mark_overflow("damson");
            f.block("work", "spend_limit", t + DAY);
            let mut c = watch_3885(&f, false);
            c.settings.overflow_wait = 1800;
            c.call_check = None; // The block stands: no call ends it.
            // Full on its plan windows, so no reading lifts the block (#3277).
            set("work", fable(t, 100.0, 100.0, None));
            let aspen = fable(t, 100.0, 20.0, Some(100.0));
            set("aspen", session_reset(aspen, t + reset));
            let mut spare = rd(t, 100.0, 100.0);
            for w in [&mut spare.windows.session, &mut spare.windows.week] {
                w.as_mut().unwrap().resets_at = None;
            }
            set("spare", spare);
            set("damson", fable(t, 0.0, 10.0, None));
            // A kept reading, so the decision has the next credit login in
            // hand whether or not the walk reads it.
            keep(&mut c, "damson", fable(t, 0.0, 10.0, None), t - 60);
            cycle(&mut c, t, Mode::Watch);
            let log = f.log();
            assert!(!f.live_is("damson"), "{reset}: {log}");
            assert_eq!(swaps_to("damson"), 0, "{reset}: {log}");
        });
    }
}
