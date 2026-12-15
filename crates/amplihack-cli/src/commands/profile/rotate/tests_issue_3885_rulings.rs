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

/// [`fable`] with an Opus week at `opus` percent as well.
fn with_opus(mut p: Probed, t: i64, opus: f64) -> Probed {
    p.windows.week_models.push(UsageWindow {
        label: "Opus".into(),
        used_percentage: opus,
        resets_at: Some(t + 2 * DAY),
        resets_text: None,
        observed_at: None,
    });
    p.reading = p.with_model_weeks(p.aggregate_reading());
    p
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

/// Beside the same Opus week, `birch` has room for Opus and Fable and
/// `aspen` for Opus only, at a lower all-models week. The counted Fable
/// week ranks `birch` first.
#[test]
fn a_counted_model_ranks_a_target_with_room_for_it_first() {
    let f = fleet(&["aspen", "birch"], &[]);
    private_run(&f, |t| {
        fable_record(&f, "work", t);
        let mut c = watch_3885(&f, false);
        set("work", with_opus(fable(t, 8.0, 23.0, None), t, 100.0));
        set(
            "aspen",
            with_opus(fable(t, 0.0, 10.0, Some(100.0)), t, 20.0),
        );
        set("birch", with_opus(fable(t, 0.0, 30.0, Some(40.0)), t, 20.0));
        set(
            "spare",
            with_opus(fable(t, 0.0, 20.0, Some(100.0)), t, 100.0),
        );
        let outcome = cycle(&mut c, t, Mode::Watch);
        let log = f.log();
        assert_eq!(outcome, CycleOutcome::Swapped, "{log}");
        assert!(f.live_is("birch"), "{log}");
    });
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
