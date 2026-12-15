//! Issue #3885, review round 5: no double move through a login the rotator
//! would leave again for the same model, and the `--overflow-wait` test read
//! on every plan login's session and all-models week.
//!
//! The tests run the real watch cycle through the harness of
//! `tests_issue_3728_walk.rs` (the parent module), with the helpers of the
//! first #3885 tests. They assert on the outcome: which login is live, the
//! decisions and the test calls.

use super::model_week_counted::{fable, fable_record, swaps_to, watch_3885};
use super::*;

/// Round 5's ruling 1, the A, B, C case: `--week-at 98 --target-week-max
/// 95`, a credit login marked. The live login is at 96% of its session and
/// 50% of its all-models week. `aspen` has session and all-models room and
/// a standing Fable record. `birch` is at 97% of its all-models week with
/// session room and room for Fable, so it holds the per-token tiers above
/// the ceiling. `aspen` would be left again for Fable, so it is no target,
/// and the first cycle moves to `birch` directly. The second cycle stays on
/// `birch`, with no move onto `aspen` or the credit login and no test call.
#[test]
fn a_login_above_the_ceiling_is_taken_before_one_left_again_for_the_model() {
    let f = fleet(&["aspen", "birch", "damson"], &[]);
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
        assert!(f.live_is("birch"), "{log}");
        let second = cycle(&mut c, t + 60, Mode::Watch);
        let log = f.log();
        assert_ne!(second, CycleOutcome::Swapped, "{log}");
        assert!(f.live_is("birch"), "{log}");
        assert_eq!(swaps_to("aspen"), 0, "{log}");
        assert_eq!(swaps_to("damson"), 0, "{log}");
        assert!(calls().is_empty(), "{log}");
    });
}

/// Round 5's ruling 2 with `--models fable` and no record: the live login at
/// 8% and 23% with its listed Fable week at 99%, between `--week-at` and
/// 100%, and `aspen` at an all-models week of 98% with room for Fable. The
/// first cycle moves onto `aspen`. In the second, `aspen` is due on its own
/// all-models week, and `work`, where the listed Fable week would count
/// again, is no target for the ordinary target rule: the second cycle keeps
/// `aspen`. With and without a credit login marked; no move onto `work` or
/// the credit login and no test call.
#[test]
fn a_listed_week_leaves_no_way_back_onto_the_login_it_left() {
    for marked in [false, true] {
        let names: &[&str] = if marked {
            &["aspen", "damson"]
        } else {
            &["aspen"]
        };
        let f = fleet(names, &[]);
        private_run(&f, |t| {
            if marked {
                f.mark_overflow("damson");
            }
            let mut c = watch_3885(&f, true);
            c.settings.target_week_max = 95;
            set("work", fable(t, 8.0, 23.0, Some(99.0)));
            set("aspen", fable(t, 0.0, 98.0, Some(40.0)));
            set("spare", fable(t, 0.0, 100.0, Some(100.0)));
            set("damson", fable(t, 0.0, 10.0, None));
            let first = cycle(&mut c, t, Mode::Watch);
            let log = f.log();
            assert_eq!(first, CycleOutcome::Swapped, "{marked}: {log}");
            assert!(f.live_is("aspen"), "{marked}: {log}");
            let second = cycle(&mut c, t + 60, Mode::Watch);
            let log = f.log();
            assert_ne!(second, CycleOutcome::Swapped, "{marked}: {log}");
            assert!(f.live_is("aspen"), "{marked}: {log}");
            assert_eq!(swaps_to("work"), 0, "{marked}: {log}");
            assert_eq!(swaps_to("damson"), 0, "{marked}: {log}");
            assert!(calls().is_empty(), "{marked}: {log}");
        });
    }
}

/// Round 5's ruling 3: `--overflow-wait 1800`, a credit login marked. The
/// live login is at 96% of its session, resetting in three hours. `aspen`
/// is at 96% of its session, resetting in ten minutes, with all-models room
/// and its Fable week spent, resetting in two days. On its session and
/// all-models week `aspen` regains room within the wait, and the named Fable
/// reset does not count, so the cycle waits: no move onto the credit login
/// and no test call.
#[test]
fn a_named_reset_on_another_plan_login_does_not_end_the_overflow_wait() {
    let f = fleet(&["aspen", "damson"], &[]);
    private_run(&f, |t| {
        f.mark_overflow("damson");
        let mut c = watch_3885(&f, false);
        c.settings.overflow_wait = 1800;
        let session_reset = |mut p: Probed, at: i64| {
            if let Some(w) = p.windows.session.as_mut() {
                w.resets_at = Some(at);
            }
            p
        };
        set(
            "work",
            session_reset(fable(t, 96.0, 50.0, None), t + 3 * 3600),
        );
        set(
            "aspen",
            session_reset(fable(t, 96.0, 20.0, Some(100.0)), t + 600),
        );
        set("spare", fable(t, 100.0, 100.0, Some(100.0)));
        set("damson", fable(t, 0.0, 10.0, None));
        cycle(&mut c, t, Mode::Watch);
        let log = f.log();
        assert!(f.live_is("work"), "{log}");
        assert_eq!(swaps_to("damson"), 0, "{log}");
        assert!(calls().is_empty(), "{log}");
    });
}
