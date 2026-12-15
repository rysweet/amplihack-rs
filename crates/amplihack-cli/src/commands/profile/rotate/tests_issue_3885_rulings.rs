//! Issue #3885, review round 1: a counted model week on the live plan login
//! at the thresholds the hosts run, with a session move, beside a week of a
//! model the flag does not name, and the two record cases of `counted`.
//!
//! The tests run the real watch cycle through the harness of
//! `tests_issue_3728_walk.rs` (the parent module), with the helpers of the
//! first #3885 tests. They assert on the outcome: which login is live, the
//! decisions and the test calls.

use super::model_week_counted::{fable, fable_record, swaps_to, watch_3885};
use super::*;
use crate::commands::profile::rotate::ledger::model_limit::{self, ModelLimit};
use crate::commands::profile::rotate::settings::{CreditFallback, HostModels, ModelSet};
use crate::commands::profile::usage_parse::UsageWindow;
use amplihack_utils::limit_model::LimitModel;

/// `p` with a week of `label` at `used` percent as well.
fn with_week(mut p: Probed, t: i64, label: &str, used: f64) -> Probed {
    p.windows.week_models.push(UsageWindow {
        label: label.into(),
        used_percentage: used,
        resets_at: Some(t + 2 * DAY),
        resets_text: None,
        observed_at: None,
    });
    p.reading = p.with_model_weeks(p.aggregate_reading());
    p
}

/// [`fable`] with an Opus week at `opus` percent as well.
fn with_opus(p: Probed, t: i64, opus: f64) -> Probed {
    with_week(p, t, "Opus", opus)
}

/// T3 at `--week-at 98 --target-week-max 95`, with the live all-models week
/// at 96% and a standing Fable record. Once with a plan login that the
/// #3689 rule would take (its only spent week is Fable's), once with none.
/// A credit login is marked with room for Fable, no reset wait holds it,
/// and a full credit fallback is named. Neither is taken: no move and no
/// test call.
#[test]
fn a_counted_week_takes_no_credit_login_or_fallback_below_the_week_ceiling() {
    for with_way in [true, false] {
        let f = fleet(&["aspen", "damson", "elm"], &[]);
        private_run(&f, |t| {
            f.mark_overflow("damson");
            fable_record(&f, "work", t);
            let mut c = watch_3885(&f, false);
            c.settings.target_week_max = 95;
            c.settings.credit_fallback = CreditFallback::of("elm");
            let session = if with_way { 0.0 } else { 99.0 };
            set("work", fable(t, 8.0, 96.0, None));
            set("aspen", fable(t, session, 20.0, Some(100.0)));
            set("spare", fable(t, session, 20.0, Some(100.0)));
            set("damson", fable(t, 0.0, 10.0, Some(40.0)));
            set("elm", fable(t, 0.0, 100.0, None));
            let outcome = cycle(&mut c, t, Mode::Watch);
            let log = f.log();
            assert_ne!(outcome, CycleOutcome::Swapped, "{with_way}: {log}");
            assert!(f.live_is("work"), "{with_way}: {log}");
            assert!(swaps().is_empty(), "{with_way}: {log}");
            assert!(calls().is_empty(), "{with_way}: {log}");
        });
    }
}

/// The live session is past `--session-at` and a Fable record stands. The
/// live login cannot serve Fable, so it has no room, as on a host without
/// the flag: the move may cross organisations, which session pressure alone
/// may not. `aspen`, in another organisation, is taken with the flag as
/// without it.
#[test]
fn a_session_move_with_a_counted_model_may_cross_as_without_the_flag() {
    for flag in [true, false] {
        let orgs = [("work", "org-a"), ("spare", "org-a"), ("aspen", "org-b")];
        let f = fleet(&["aspen"], &orgs);
        private_run(&f, |t| {
            fable_record(&f, "work", t);
            let mut c = watch_3885(&f, false);
            if !flag {
                c.settings.overflow_ignores_model_week = ModelSet::default();
            }
            set("work", fable(t, 96.0, 23.0, None));
            set("aspen", fable(t, 10.0, 20.0, Some(40.0)));
            set("spare", fable(t, 99.0, 20.0, Some(40.0)));
            let outcome = cycle(&mut c, t, Mode::Watch);
            let log = f.log();
            assert_eq!(outcome, CycleOutcome::Swapped, "{flag}: {log}");
            assert!(f.live_is("aspen"), "{flag}: {log}");
            assert!(calls().is_empty(), "{flag}: {log}");
        });
    }
}

/// The live login's Opus week, which the flag does not name, is spent, and
/// a Fable record stands. `aspen` has room for Opus and its Fable week is
/// spent. The counted Fable week ranks logins with room for it first and
/// removes none: with no such login, `aspen` is still taken, not the credit
/// login.
#[test]
fn a_counted_model_ranks_targets_and_removes_none_beside_an_unnamed_week() {
    let f = fleet(&["aspen", "damson"], &[]);
    private_run(&f, |t| {
        f.mark_overflow("damson");
        fable_record(&f, "work", t);
        let mut c = watch_3885(&f, false);
        set("work", with_opus(fable(t, 8.0, 23.0, None), t, 100.0));
        set(
            "aspen",
            with_opus(fable(t, 0.0, 20.0, Some(100.0)), t, 20.0),
        );
        set(
            "spare",
            with_opus(fable(t, 0.0, 20.0, Some(100.0)), t, 100.0),
        );
        set("damson", fable(t, 0.0, 10.0, Some(40.0)));
        let outcome = cycle(&mut c, t, Mode::Watch);
        let log = f.log();
        assert_eq!(outcome, CycleOutcome::Swapped, "{log}");
        assert!(f.live_is("aspen"), "{log}");
        assert_eq!(swaps_to("damson"), 0, "{log}");
        assert!(calls().is_empty(), "{log}");
    });
}

/// Beside the same Opus week, at `--week-at 90 --margin 3`, both plan
/// targets have room for Opus and one other model week spent. `aspen` has
/// its Fable week at `--week-at` and more room by the ranking. `birch` has
/// room for Fable, its Sonnet week at 92% and a session of `birch_session`.
/// A credit login is marked. Room for the counted Fable week ranks first:
/// with `birch` at 92%, which the session rules of #1906 take, `birch` is
/// taken, though the ranking alone takes `aspen`. At 93%, which those rules
/// do not take, `aspen` is taken. The credit login is never taken and no
/// test call is made.
#[test]
fn a_counted_model_ranks_a_target_with_room_for_it_first() {
    for (birch_session, want) in [(92.0, "birch"), (93.0, "aspen")] {
        let f = fleet(&["aspen", "birch", "damson"], &[]);
        private_run(&f, |t| {
            f.mark_overflow("damson");
            fable_record(&f, "work", t);
            let mut c = watch_3885(&f, false);
            (c.settings.week_at, c.settings.margin) = (90, 3);
            set("work", with_opus(fable(t, 8.0, 23.0, None), t, 100.0));
            set("aspen", with_opus(fable(t, 0.0, 10.0, Some(90.0)), t, 20.0));
            let birch = with_opus(fable(t, birch_session, 30.0, Some(40.0)), t, 20.0);
            set("birch", with_week(birch, t, "Sonnet", 92.0));
            set(
                "spare",
                with_opus(fable(t, 0.0, 20.0, Some(100.0)), t, 100.0),
            );
            set("damson", fable(t, 0.0, 10.0, Some(40.0)));
            let outcome = cycle(&mut c, t, Mode::Watch);
            let log = f.log();
            assert_eq!(outcome, CycleOutcome::Swapped, "{birch_session}: {log}");
            assert!(f.live_is(want), "{birch_session}: {log}");
            assert_eq!(swaps_to("damson"), 0, "{birch_session}: {log}");
            assert!(calls().is_empty(), "{birch_session}: {log}");
        });
    }
}

/// Review round 2, major 1: at `--week-at 90 --target-week-max 95`, the
/// live all-models week at 93% and its Fable week spent, with a credit
/// login marked that has room. The all-models week needs a swap by
/// `--week-at` but has room by `--target-week-max`, so the named week may
/// not tip the host onto credits: with no record and with a standing Fable
/// record, each once with a plan login the #3689 way would take and once
/// with none. No move onto the credit login and no test call.
#[test]
fn a_named_week_takes_no_credit_login_between_the_week_thresholds() {
    for (recorded, with_way) in [(false, true), (false, false), (true, true), (true, false)] {
        let f = fleet(&["aspen", "damson"], &[]);
        private_run(&f, |t| {
            f.mark_overflow("damson");
            if recorded {
                fable_record(&f, "work", t);
            }
            let mut c = watch_3885(&f, false);
            (c.settings.week_at, c.settings.target_week_max) = (90, 95);
            let week = if with_way { 20.0 } else { 97.0 };
            set("work", fable(t, 18.0, 93.0, Some(100.0)));
            set("aspen", fable(t, 0.0, week, Some(100.0)));
            set("spare", fable(t, 0.0, week, Some(100.0)));
            set("damson", fable(t, 0.0, 10.0, None));
            cycle(&mut c, t, Mode::Watch);
            let log = f.log();
            let case = format!("{recorded} {with_way}");
            assert!(!f.live_is("damson"), "{case}: {log}");
            assert_eq!(swaps_to("damson"), 0, "{case}: {log}");
            assert!(calls().is_empty(), "{case}: {log}");
        });
    }
}

/// A standing Fable record, with `--models opus`, which does not name
/// Fable. The record does not count on this host, so the named Fable week
/// alone makes no move due, as in #3799.
#[test]
fn a_record_for_a_model_the_host_does_not_list_makes_no_move_due() {
    let f = fleet(&["aspen"], &[]);
    private_run(&f, |t| {
        fable_record(&f, "work", t);
        let mut c = watch_3885(&f, false);
        c.settings.models = HostModels::of(&[LimitModel::Opus]);
        set("work", fable(t, 8.0, 23.0, None));
        set("aspen", fable(t, 60.0, 20.0, Some(40.0)));
        set("spare", fable(t, 0.0, 20.0, Some(100.0)));
        let outcome = cycle(&mut c, t, Mode::Watch);
        let log = f.log();
        assert_ne!(outcome, CycleOutcome::Swapped, "{log}");
        assert!(f.live_is("work"), "{log}");
        assert!(swaps().is_empty(), "{log}");
    });
}

/// A Fable record with no stated reset, met ten minutes before `t`. The
/// live login reports a spent Fable week. Read before the record, the week
/// leaves the record standing and the move is due; read after it, the
/// reading ends the record, which stood only until then, and the named week
/// alone makes no move due.
#[test]
fn a_record_with_no_stated_reset_ends_at_the_next_reading() {
    for read_after in [false, true] {
        let f = fleet(&["aspen"], &[]);
        private_run(&f, |t| {
            let mut l = f.e.rs.load_ledger().unwrap().unwrap();
            let at = t - 600;
            let rec = ModelLimit {
                at,
                until: at + 7 * DAY,
                stated: false,
                credit: false,
            };
            assert!(
                model_limit::insert(&mut l, &name("work"), LimitModel::Fable, rec, at).unwrap()
            );
            f.e.rs.save_ledger(&l).unwrap();
            let mut c = watch_3885(&f, false);
            let mut work = fable(t, 8.0, 23.0, Some(100.0));
            work.windows.week_models[0].observed_at = Some(if read_after { t } else { at - 600 });
            set("work", work);
            set("aspen", fable(t, 60.0, 20.0, Some(40.0)));
            set("spare", fable(t, 0.0, 20.0, Some(100.0)));
            let outcome = cycle(&mut c, t, Mode::Watch);
            let log = f.log();
            assert_eq!(f.live_is("aspen"), !read_after, "{read_after}: {log}");
            assert_eq!(outcome == CycleOutcome::Swapped, !read_after, "{log}");
        });
    }
}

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
/// 23% with a standing Fable record and its Fable week at `fable` percent.
/// The counted Fable week makes the move due, so the live login has no room
/// for Fable and may cross as any live login with no room may: `aspen`, in
/// `org-a`, has its Fable week spent, so the move goes to `birch` in
/// `org-b`, which has room for Fable. No test call.
#[test]
fn a_counted_move_crosses_as_a_live_login_with_no_room() {
    for fable_week in [99.0, 100.0] {
        let orgs = [("work", "org-a"), ("aspen", "org-a"), ("birch", "org-b")];
        let f = fleet(&["aspen", "birch"], &orgs);
        private_run(&f, |t| {
            fable_record(&f, "work", t);
            let mut c = watch_3885(&f, false);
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
