//! Issue #3885: a live plan login on which steps of a model stop, with that
//! model named by `--overflow-ignores-model-week`.
//!
//! - A standing step limit record (#3706) for the named model on the live
//!   plan login makes a move due. Without the record, the named model's
//!   spent week alone makes none (#3799).
//! - With `--models` (#3818) naming the model, its spent week on the live
//!   login makes a move due whatever the flag says.
//! - The move goes only to a plan login with room for that model. With none,
//!   the cycle stays, and no credit login is tried for that model.
//!
//! The tests run the real watch cycle through the harness of
//! `tests_issue_3728_walk.rs` (the parent module), as the #3799 tests do.
//! They assert on the outcome: which login is live, the decisions, the
//! reads and the test calls.

use super::*;
use crate::commands::profile::rotate::ledger::model_limit::{self, ModelLimit};
use crate::commands::profile::rotate::settings::{HostModels, ModelSet, Settings};
use crate::commands::profile::usage_parse::UsageWindow;
use amplihack_utils::limit_model::LimitModel;

/// A watch with no hold or margin, `--week-at 98` and
/// `--overflow-ignores-model-week fable`; `listed` sets `--models fable`.
pub(super) fn watch_3885(f: &Fleet, listed: bool) -> Ctx {
    let mut c = watch(f);
    c.settings = Settings {
        session_at: 95,
        week_at: 98,
        target_week_max: 99,
        overflow_wait: 0,
        hold: 0,
        margin: 0,
        ..reporter()
    };
    c.settings.overflow_ignores_model_week = ModelSet::of(&["fable"]);
    if listed {
        c.settings.models = HostModels::of(&[LimitModel::Fable]);
    }
    c
}

/// [`rd`] with a Fable week at `fable` percent, or none.
pub(super) fn fable(t: i64, session: f64, week: f64, fable: Option<f64>) -> Probed {
    let mut p = rd(t, session, week);
    p.windows.week_models = fable
        .map(|used| UsageWindow {
            label: "Fable".into(),
            used_percentage: used,
            resets_at: Some(t + 2 * DAY),
            resets_text: None,
            observed_at: None,
        })
        .into_iter()
        .collect();
    p.reading = p.with_model_weeks(p.aggregate_reading());
    p
}

/// Writes a stated Fable record for `who`, met ten minutes before `t` and
/// ending in three days, by the step's own insert rule.
pub(super) fn fable_record(f: &Fleet, who: &str, t: i64) {
    let mut l = f.e.rs.load_ledger().unwrap().unwrap();
    let at = t - 600;
    let rec = ModelLimit {
        at,
        until: t + 3 * DAY,
        stated: true,
        credit: false,
    };
    assert!(model_limit::insert(&mut l, &name(who), LimitModel::Fable, rec, at).unwrap());
    f.e.rs.save_ledger(&l).unwrap();
}

/// The line written right after the `swap` line of `log`, if any. The swap
/// line is the one whose text after the timestamp starts with `swap `, as
/// the #2211 and #3181 tests find it, so `wake: swap due` is not taken.
pub(super) fn after_swap(log: &str) -> Option<&str> {
    let mut lines = log.lines();
    lines.find(|l| {
        l.split_once(' ')
            .is_some_and(|(_, m)| m.starts_with("swap "))
    })?;
    lines.next()
}

/// The swap decisions the cycles made onto `who`.
pub(super) fn swaps_to(who: &str) -> usize {
    DECIDED.with(|d| {
        let who = name(who);
        let d = d.borrow();
        d.iter()
            .filter(|d| matches!(d, Decision::Swap { to, .. } if *to == who))
            .count()
    })
}

/// T1, pair A. The live login has session and all-models room and a
/// standing Fable record, with no Fable week of its own (the login reports
/// none) or a measured one at 100%. `aspen` has room for Fable, and the
/// cycle moves to it. `spare` has its Fable week spent and is passed over.
#[test]
fn a_standing_record_for_a_named_model_makes_a_move_due() {
    for measured in [None, Some(100.0)] {
        let f = fleet(&["aspen"], &[]);
        private_run(&f, |t| {
            fable_record(&f, "work", t);
            let mut c = watch_3885(&f, false);
            set("work", fable(t, 8.0, 23.0, measured));
            set("aspen", fable(t, 60.0, 20.0, Some(40.0)));
            set("spare", fable(t, 0.0, 20.0, Some(100.0)));
            let outcome = cycle(&mut c, t, Mode::Watch);
            let log = f.log();
            assert_eq!(outcome, CycleOutcome::Swapped, "{measured:?}: {log}");
            assert!(f.live_is("aspen"), "{measured:?}: {log}");
            assert_eq!(swaps_to("spare"), 0, "{log}");
            assert!(calls().is_empty(), "{log}");
            // The decision did not judge the live login on its aggregate
            // alone, and the walk agrees that the move is due.
            assert_eq!(judged(), vec![(false, true)], "{log}");
            // The line right after the swap line names the counted model.
            let next = after_swap(&log).unwrap_or_default();
            assert!(next.contains("Fable"), "{measured:?}: {log}");
        });
    }
}

/// T1, pair B. The same live login with its Fable week spent and no record:
/// the named model's week alone makes no move due, as in #3799.
#[test]
fn without_the_record_a_named_model_week_still_makes_no_move_due() {
    let f = fleet(&["aspen"], &[]);
    private_run(&f, |t| {
        let mut c = watch_3885(&f, false);
        set("work", fable(t, 8.0, 23.0, Some(100.0)));
        set("aspen", fable(t, 60.0, 20.0, Some(40.0)));
        set("spare", fable(t, 0.0, 20.0, Some(100.0)));
        let outcome = cycle(&mut c, t, Mode::Watch);
        let log = f.log();
        assert_ne!(outcome, CycleOutcome::Swapped, "{log}");
        assert!(f.live_is("work"), "{log}");
        assert!(swaps().is_empty(), "{log}");
        assert_eq!(judged(), vec![(true, false)], "{log}");
    });
}

/// T2. `--models fable` and the flag both name Fable, and the live login's
/// measured Fable week is spent. The move is due and goes to `aspen`, which
/// has room for Fable, not to `birch`, which has more session room but its
/// Fable week at `--week-at`.
#[test]
fn a_spent_week_of_a_listed_model_makes_a_move_due_despite_the_flag() {
    let f = fleet(&["aspen", "birch"], &[]);
    private_run(&f, |t| {
        let mut c = watch_3885(&f, true);
        set("work", fable(t, 8.0, 23.0, Some(100.0)));
        set("aspen", fable(t, 60.0, 20.0, Some(40.0)));
        set("birch", fable(t, 0.0, 10.0, Some(98.0)));
        set("spare", fable(t, 0.0, 20.0, Some(100.0)));
        let outcome = cycle(&mut c, t, Mode::Watch);
        let log = f.log();
        assert_eq!(outcome, CycleOutcome::Swapped, "{log}");
        assert!(f.live_is("aspen"), "{log}");
        assert_eq!((swaps_to("birch"), swaps_to("spare")), (0, 0), "{log}");
        assert!(calls().is_empty(), "{log}");
        assert_eq!(judged(), vec![(false, true)], "{log}");
        assert!(
            after_swap(&log).unwrap_or_default().contains("Fable"),
            "{log}"
        );
    });
}

/// T3. A standing Fable record on the live login, every plan login with its
/// Fable week at or above `--week-at`, and a credit login with room: once
/// with no Fable week, once with its Fable week below `--week-at`. The flag
/// keeps the credit login out either way: no move, and no test call.
#[test]
fn with_no_plan_login_with_room_for_the_model_no_credit_login_is_taken() {
    for credit_fable in [None, Some(40.0)] {
        let f = fleet(&["aspen", "damson"], &[]);
        private_run(&f, |t| {
            f.mark_overflow("damson");
            fable_record(&f, "work", t);
            let mut c = watch_3885(&f, false);
            set("work", fable(t, 8.0, 23.0, None));
            set("aspen", fable(t, 0.0, 20.0, Some(98.0)));
            set("spare", fable(t, 0.0, 20.0, Some(100.0)));
            set("damson", fable(t, 0.0, 10.0, credit_fable));
            let outcome = cycle(&mut c, t, Mode::Watch);
            let log = f.log();
            assert_ne!(outcome, CycleOutcome::Swapped, "{credit_fable:?}: {log}");
            assert!(f.live_is("work"), "{credit_fable:?}: {log}");
            assert!(swaps().is_empty(), "{credit_fable:?}: {log}");
            assert!(calls().is_empty(), "{credit_fable:?}: {log}");
        });
    }
}

/// T4. The live login's session is spent and a Fable record stands on it.
/// The session alone makes the move due, so no model week narrows its
/// targets, as before #3885: it goes to a plan login with session room even
/// though its Fable week is spent, and not to the credit login.
#[test]
fn a_session_move_is_not_narrowed_by_a_counted_model_week() {
    let f = fleet(&["aspen", "damson"], &[]);
    private_run(&f, |t| {
        f.mark_overflow("damson");
        fable_record(&f, "work", t);
        let mut c = watch_3885(&f, false);
        set("work", fable(t, 99.0, 23.0, None));
        set("aspen", fable(t, 0.0, 20.0, Some(100.0)));
        set("spare", fable(t, 60.0, 20.0, Some(100.0)));
        set("damson", fable(t, 0.0, 10.0, Some(40.0)));
        let outcome = cycle(&mut c, t, Mode::Watch);
        let log = f.log();
        assert_eq!(outcome, CycleOutcome::Swapped, "{log}");
        assert!(f.live_is("aspen") || f.live_is("spare"), "{log}");
        assert_eq!(swaps_to("damson"), 0, "{log}");
        assert!(calls().is_empty(), "{log}");
        // No model counted for this move, so no line naming one follows it.
        assert!(
            !after_swap(&log).unwrap_or_default().contains("Fable"),
            "{log}"
        );
    });
}
