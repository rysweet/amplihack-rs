//! Issue #3885, review rounds 3 and 4: a named model's week never tips the
//! host onto a credit login, the API key or the credit fallback where the
//! live login's session and all-models week alone would not; a counted move
//! may take weekly room above the ceiling, ranking keeps the organisation
//! pool, and the rotator never moves back onto a login it would leave again
//! for the same model.
//!
//! The tests run the real watch cycle through the harness of
//! `tests_issue_3728_walk.rs` (the parent module), with the helpers of the
//! first #3885 tests. They assert on the outcome: which login is live, the
//! decisions and the test calls.

use super::model_week_counted::{fable, fable_record, swaps_to, watch_3885};
use super::model_week_rulings::with_opus;
use super::*;
use crate::commands::profile::rotate::settings::CreditFallback;

/// Review round 3, major 2, and round 3's ruling 1: at `--week-at 98
/// --target-week-max 95`, the live all-models week at 99% with session room
/// and its Fable week spent, with no other plan login with room, a credit
/// login marked and a credit fallback named that credits would carry (no
/// plan room of its own, no block). Issue #3860 holds credits off for a
/// live login above the ceiling with session room, judged on its session
/// and all-models week, and the fallback hook judges the live room on the
/// same reading, so the named Fable week may not tip the host onto either:
/// with no record and with a standing Fable record. No swap and no test
/// call.
#[test]
fn a_named_week_takes_no_credit_login_above_the_week_ceiling() {
    for recorded in [false, true] {
        let f = fleet(&["aspen", "damson", "elm"], &[]);
        private_run(&f, |t| {
            f.mark_overflow("damson");
            if recorded {
                fable_record(&f, "work", t);
            }
            let mut c = watch_3885(&f, false);
            c.settings.target_week_max = 95;
            c.settings.credit_fallback = CreditFallback::of("elm");
            set("work", fable(t, 18.0, 99.0, Some(100.0)));
            set("aspen", fable(t, 0.0, 100.0, Some(100.0)));
            set("spare", fable(t, 0.0, 100.0, Some(100.0)));
            set("damson", fable(t, 0.0, 10.0, None));
            set("elm", fable(t, 0.0, 100.0, None));
            cycle(&mut c, t, Mode::Watch);
            let log = f.log();
            assert!(f.live_is("work"), "{recorded}: {log}");
            assert!(swaps().is_empty(), "{recorded}: {log}");
            assert!(calls().is_empty(), "{recorded}: {log}");
        });
    }
}

/// Round 3's ruling 1, the session case: the live session at 96%, at or
/// above `--session-at` and below 100%, its all-models week at 23% and its
/// Fable week spent, every other plan login full and a credit fallback
/// named that credits would carry. On its session and all-models week
/// alone the live login still has room, so the fallback hook leaves the
/// fallback untaken: with no record and with a standing Fable record. No
/// move onto the fallback and no test call.
#[test]
fn a_named_week_takes_no_credit_fallback_past_the_session_line() {
    for recorded in [false, true] {
        let f = fleet(&["aspen", "elm"], &[]);
        private_run(&f, |t| {
            if recorded {
                fable_record(&f, "work", t);
            }
            let mut c = watch_3885(&f, false);
            c.settings.credit_fallback = CreditFallback::of("elm");
            set("work", fable(t, 96.0, 23.0, Some(100.0)));
            set("aspen", fable(t, 0.0, 100.0, Some(100.0)));
            set("spare", fable(t, 0.0, 100.0, Some(100.0)));
            set("elm", fable(t, 0.0, 100.0, None));
            cycle(&mut c, t, Mode::Watch);
            let log = f.log();
            assert!(f.live_is("work"), "{recorded}: {log}");
            assert_eq!(swaps_to("elm"), 0, "{recorded}: {log}");
            assert!(calls().is_empty(), "{recorded}: {log}");
        });
    }
}

/// Round 3's ruling 3: the live session at 96%, its all-models week at 50%
/// and its Fable week spent, every other plan login full, and the API key
/// the only per-token profile. The overflow rule reads the live login's
/// eligibility on its session and all-models week, as the live test of
/// #3860 does, so an eligible live login at or above `--session-at` holds
/// the API key unused as it would with no model week spent: with no record
/// and with a standing Fable record. No move onto the key.
#[test]
fn a_named_week_takes_no_api_key_past_the_session_line() {
    for recorded in [false, true] {
        let f = fleet(&["aspen"], &[]);
        private_run(&f, |t| {
            if recorded {
                fable_record(&f, "work", t);
            }
            let mut c = watch_3885(&f, false);
            api_key(&f, &mut c);
            set("work", fable(t, 96.0, 50.0, Some(100.0)));
            set("aspen", fable(t, 0.0, 100.0, Some(100.0)));
            set("spare", fable(t, 0.0, 100.0, Some(100.0)));
            cycle(&mut c, t, Mode::Watch);
            let log = f.log();
            assert_eq!(key_moves(), 0, "{recorded}: {log}");
            assert!(f.live_is("work"), "{recorded}: {log}");
        });
    }
}

/// Round 3's ruling 4: a counted move may take weekly room above the
/// ceiling, which is plan capacity (#3898 uses it before credits). At
/// `--week-at 98 --target-week-max 95`, the live login at 8% and 23% with a
/// standing Fable record, and `aspen` the one other plan login with room for
/// Fable, at an all-models week of 97% with session room. The cycle moves
/// to `aspen`, with no test call.
#[test]
fn a_counted_move_takes_weekly_room_above_the_ceiling() {
    let f = fleet(&["aspen"], &[]);
    private_run(&f, |t| {
        fable_record(&f, "work", t);
        let mut c = watch_3885(&f, false);
        c.settings.target_week_max = 95;
        set("work", fable(t, 8.0, 23.0, Some(100.0)));
        set("aspen", fable(t, 0.0, 97.0, Some(40.0)));
        set("spare", fable(t, 0.0, 20.0, Some(100.0)));
        let outcome = cycle(&mut c, t, Mode::Watch);
        let log = f.log();
        assert_eq!(outcome, CycleOutcome::Swapped, "{log}");
        assert!(f.live_is("aspen"), "{log}");
        assert_eq!(swaps_to("spare"), 0, "{log}");
        assert!(calls().is_empty(), "{log}");
    });
}

/// Round 3's ruling 5, ranking: the live login in `org-a` with its Opus
/// week spent (the flag does not name Opus) and a standing Fable record.
/// `aspen`, in `org-a`, has room for Opus and its Fable week at `--week-at`;
/// `birch`, in `org-b`, has room for both. The Opus week makes the move due
/// and the counted Fable week only ranks targets, so its first pass stays in
/// the organisation group the second pass uses: `aspen` in `org-a`, not
/// `birch`. No test call.
#[test]
fn a_counted_model_that_only_ranks_keeps_the_organisation_pool() {
    let orgs = [("work", "org-a"), ("aspen", "org-a"), ("birch", "org-b")];
    let f = fleet(&["aspen", "birch"], &orgs);
    private_run(&f, |t| {
        fable_record(&f, "work", t);
        let mut c = watch_3885(&f, false);
        set("work", with_opus(fable(t, 8.0, 23.0, None), t, 100.0));
        set("aspen", with_opus(fable(t, 0.0, 20.0, Some(98.0)), t, 20.0));
        set("birch", with_opus(fable(t, 0.0, 20.0, Some(40.0)), t, 20.0));
        set("spare", with_opus(fable(t, 0.0, 100.0, None), t, 100.0));
        let outcome = cycle(&mut c, t, Mode::Watch);
        let log = f.log();
        assert_eq!(outcome, CycleOutcome::Swapped, "{log}");
        assert!(f.live_is("aspen"), "{log}");
        assert_eq!(swaps_to("birch"), 0, "{log}");
        assert!(calls().is_empty(), "{log}");
    });
}

/// Round 3's ruling 5, a counted move: the live login in `org-a` at 8% and
/// 23% with its Fable week at `fable_week` percent: at 99% with `--models
/// fable` and no record (round 4's minor 4, the measured week at or above
/// `--week-at` of #3368), at 100% with a standing Fable record. The counted
/// Fable week makes the move due, so the live login has no room for Fable
/// and may cross as any live login spent on its week may: `aspen`, in
/// `org-a`, has its Fable week spent, so the move goes to `birch` in
/// `org-b`, which has room for Fable. No test call.
#[test]
fn a_counted_move_crosses_as_a_live_login_with_no_room() {
    for fable_week in [99.0, 100.0] {
        let orgs = [("work", "org-a"), ("aspen", "org-a"), ("birch", "org-b")];
        let f = fleet(&["aspen", "birch"], &orgs);
        let listed = fable_week < 100.0;
        private_run(&f, |t| {
            if !listed {
                fable_record(&f, "work", t);
            }
            let mut c = watch_3885(&f, listed);
            set("work", fable(t, 8.0, 23.0, Some(fable_week)));
            set("aspen", fable(t, 0.0, 20.0, Some(100.0)));
            set("birch", fable(t, 0.0, 20.0, Some(40.0)));
            set("spare", fable(t, 0.0, 100.0, Some(100.0)));
            let outcome = cycle(&mut c, t, Mode::Watch);
            let log = f.log();
            assert_eq!(outcome, CycleOutcome::Swapped, "{fable_week}: {log}");
            assert!(f.live_is("birch"), "{fable_week}: {log}");
            assert!(calls().is_empty(), "{fable_week}: {log}");
        });
    }
}

/// Round 4's ruling 1: `--session-at 95`, the live session at 96% and its
/// all-models week at 50% in `org-a`, its Fable week spent, every other plan
/// login full, and a credit login marked in `org-b` with room and its
/// session below `--session-at`. On its session and all-models week alone
/// the live login has room, and session pressure alone may not cross, so
/// the credit login is out of reach: with a standing Fable record, and with
/// `--models fable` and no record. No move onto the credit login and no
/// test call.
#[test]
fn a_counted_week_crosses_onto_no_credit_login() {
    for listed in [false, true] {
        let orgs = [
            ("work", "org-a"),
            ("spare", "org-a"),
            ("aspen", "org-a"),
            ("damson", "org-b"),
        ];
        let f = fleet(&["aspen", "damson"], &orgs);
        private_run(&f, |t| {
            f.mark_overflow("damson");
            if !listed {
                fable_record(&f, "work", t);
            }
            let mut c = watch_3885(&f, listed);
            set("work", fable(t, 96.0, 50.0, Some(100.0)));
            set("aspen", fable(t, 100.0, 100.0, Some(100.0)));
            set("spare", fable(t, 100.0, 100.0, Some(100.0)));
            set("damson", fable(t, 10.0, 10.0, None));
            cycle(&mut c, t, Mode::Watch);
            let log = f.log();
            assert!(f.live_is("work"), "{listed}: {log}");
            assert_eq!(swaps_to("damson"), 0, "{listed}: {log}");
            assert!(calls().is_empty(), "{listed}: {log}");
        });
    }
}

/// Round 4's ruling 2: round 3's ruling 4 case at `--week-at 98
/// --target-week-max 95`, with `aspen` at an all-models week of 98%, at
/// `--week-at`, and a credit login marked. The first cycle moves onto
/// `aspen`. In the second, `aspen` is due on its own all-models week, and
/// `work`, where the Fable record still stands, would be left again for
/// Fable, so it is no way back: the second cycle keeps `aspen`, with no move
/// onto `work` or the credit login and no test call.
#[test]
fn a_counted_move_has_no_way_back_onto_the_login_it_left() {
    let f = fleet(&["aspen", "damson"], &[]);
    private_run(&f, |t| {
        f.mark_overflow("damson");
        fable_record(&f, "work", t);
        let mut c = watch_3885(&f, false);
        c.settings.target_week_max = 95;
        set("work", fable(t, 8.0, 23.0, Some(100.0)));
        set("aspen", fable(t, 0.0, 98.0, Some(40.0)));
        set("spare", fable(t, 0.0, 100.0, Some(100.0)));
        set("damson", fable(t, 0.0, 10.0, None));
        let first = cycle(&mut c, t, Mode::Watch);
        let log = f.log();
        assert_eq!(first, CycleOutcome::Swapped, "{log}");
        assert!(f.live_is("aspen"), "{log}");
        let second = cycle(&mut c, t + 60, Mode::Watch);
        let log = f.log();
        assert_ne!(second, CycleOutcome::Swapped, "{log}");
        assert!(f.live_is("aspen"), "{log}");
        assert_eq!(swaps_to("work"), 0, "{log}");
        assert_eq!(swaps_to("damson"), 0, "{log}");
        assert!(calls().is_empty(), "{log}");
    });
}

/// Round 4's ruling 3: the live session at 96%, resetting in ten minutes,
/// its all-models week at 50% and its Fable week spent, resetting in two
/// days; every other plan login full, a credit login marked with its session
/// below `--session-at`, and `--overflow-wait 1800`. The live login regains
/// room at its session reset, within the wait, and the named Fable week's
/// reset does not count, so the cycle waits: with no record and with a
/// standing Fable record. No move onto the credit login and no test call.
#[test]
fn a_named_reset_does_not_end_the_overflow_wait() {
    for recorded in [false, true] {
        let f = fleet(&["aspen", "damson"], &[]);
        private_run(&f, |t| {
            f.mark_overflow("damson");
            if recorded {
                fable_record(&f, "work", t);
            }
            let mut c = watch_3885(&f, false);
            c.settings.overflow_wait = 1800;
            let mut work = fable(t, 96.0, 50.0, Some(100.0));
            if let Some(w) = work.windows.session.as_mut() {
                w.resets_at = Some(t + 600);
            }
            set("work", work);
            set("aspen", fable(t, 100.0, 100.0, Some(100.0)));
            set("spare", fable(t, 100.0, 100.0, Some(100.0)));
            set("damson", fable(t, 10.0, 10.0, None));
            cycle(&mut c, t, Mode::Watch);
            let log = f.log();
            assert!(f.live_is("work"), "{recorded}: {log}");
            assert_eq!(swaps_to("damson"), 0, "{recorded}: {log}");
            assert!(calls().is_empty(), "{recorded}: {log}");
        });
    }
}
