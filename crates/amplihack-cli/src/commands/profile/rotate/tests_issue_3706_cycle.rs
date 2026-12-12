//! Issue #3706: a step's record of a limit on one model counts, in the
//! rotator's cycle, as no room for that model, exactly as a per-model week
//! at 100% does, for the live login and for targets alike.
//!
//! Each test runs the real `run_cycle` on the shared scenario fixture: a
//! private HOME and profile root in a temporary folder, `work` live, and
//! scripted readings on a synthetic clock. The record is written into the
//! fixture's own rotate ledger, as a step would leave it. The tests assert
//! on decisions, the live login, the ledger and the number of lines; none
//! pins the wording of a line. Logins are generic names.

use super::super::cycle::{Ctx, CycleOutcome};
use super::super::decide::target_seen::tests_issue_2910_fixture::{Fleet, lines_with, name};
use super::super::decide::{Decision, Probed, Reading, Reason};
use super::super::ledger::model_limit::{self, ModelLimit};
use super::super::log::msg;
use super::super::settings::ModelSet;
use super::tests_issue_3670::{SCENARIO, cycle, exercise, reading};
use amplihack_utils::limit_model::LimitModel;

const HOUR: i64 = 3_600;
const DAY: i64 = 86_400;
const FABLE: LimitModel = LimitModel::Fable;

/// Writes a step's Fable record for `who`, met ten minutes before `start`,
/// ending at `until`, by the step's own insert rule.
fn record(f: &Fleet, who: &str, start: i64, until: i64, stated: bool) {
    let mut l = f.e.rs.load_ledger().unwrap().unwrap();
    let rec = ModelLimit {
        at: start - 600,
        until,
        stated,
        credit: false,
    };
    assert!(model_limit::insert(&mut l, &name(who), FABLE, rec, start - 600).unwrap());
    f.e.rs.save_ledger(&l).unwrap();
}

/// A stated Fable record for `who` ending three days after `start`.
fn fable_record(f: &Fleet, who: &str, start: i64) {
    record(f, who, start, start + 3 * DAY, true);
}

fn decisions() -> Vec<Decision> {
    SCENARIO.with(|s| s.borrow().decisions.iter().map(|d| d.1.clone()).collect())
}

/// The live probe the first decision was taken on.
fn decided_live() -> Probed {
    SCENARIO.with(|s| s.borrow().decisions[0].0.clone())
}

fn overflow_in() -> bool {
    decisions().iter().any(|d| {
        matches!(
            d,
            Decision::Swap {
                reason: Reason::OverflowIn,
                ..
            }
        )
    })
}

fn confirm_with(p: &Probed) {
    SCENARIO.with(|s| s.borrow_mut().confirmation = Some(p.clone()));
}

/// Whether `p` presents its Fable week as spent.
fn fable_spent(p: &Probed) -> bool {
    p.windows
        .week_models
        .iter()
        .any(|w| LimitModel::parse(&w.label) == Some(FABLE) && w.used_percentage >= 100.0)
}

fn records(f: &Fleet) -> usize {
    f.e.rs.load_ledger().unwrap().unwrap().model_limits.len()
}

fn name_fable(ctx: &mut Ctx) {
    ctx.settings.overflow_ignores_model_week = ModelSet::of(&["Fable"]);
}

/// The live login of #3706: room in its session and all-models week, and no
/// Fable week at all in its readings.
fn live_without_fable_week(start: i64) -> Probed {
    reading(start, 45.0, 76.0, &[])
}

// --- (1) and (4): the live login ------------------------------------------------------------

#[test]
fn a_fable_record_on_the_live_login_makes_a_swap_due_to_a_login_with_fable_room() {
    exercise(&["other"], |f, ctx, start| {
        fable_record(f, "work", start);
        fable_record(f, "spare", start);
        // `spare` has the most room, but its own Fable record leaves it none
        // for Fable; `other` has a Fable week with room.
        let other = reading(start, 20.0, 60.0, &[(40.0, start + 2 * DAY)]);
        confirm_with(&other);
        let table = [("spare", reading(start, 30.0, 50.0, &[])), ("other", other)];
        let raw = live_without_fable_week(start);
        let outcome = cycle(ctx, start, raw.clone(), &table);
        assert_eq!(outcome, CycleOutcome::Swapped, "{}", f.log());
        assert!(f.live_is("other"));
        // (4) The record is no block, and the login's session and all-models
        // figures are as read.
        let l = f.e.rs.load_ledger().unwrap().unwrap();
        assert!(l.overflow_blocked.is_empty(), "{:?}", l.overflow_blocked);
        let live = decided_live();
        assert_eq!(live.aggregate_reading(), raw.aggregate_reading());
        assert!(matches!(live.reading, Reading::Exhausted { .. }));
        // Only Fable is presented as spent.
        let spent: Vec<&str> = live
            .windows
            .week_models
            .iter()
            .filter(|w| w.used_percentage >= 100.0)
            .map(|w| w.label.as_str())
            .collect();
        assert_eq!(spent, ["Fable"]);
    });
}

#[test]
fn without_a_record_the_same_live_login_stays() {
    exercise(&["other"], |f, ctx, start| {
        let other = reading(start, 20.0, 60.0, &[(40.0, start + 2 * DAY)]);
        let table = [("spare", reading(start, 30.0, 50.0, &[])), ("other", other)];
        let outcome = cycle(ctx, start, live_without_fable_week(start), &table);
        assert_ne!(outcome, CycleOutcome::Swapped);
        assert!(f.live_is("work"));
        assert_eq!(decisions()[0], Decision::Stay);
    });
}

// --- (2): a target with the record ----------------------------------------------------------

/// A live login with no session room, so a move is due, and two targets
/// alike but for `spare` having a little more room.
fn due(start: i64) -> (Probed, [(&'static str, Probed); 2]) {
    let live = reading(start, 99.0, 68.0, &[]);
    let table = [
        ("spare", reading(start, 10.0, 40.0, &[])),
        ("other", reading(start, 10.0, 45.0, &[])),
    ];
    (live, table)
}

#[test]
fn a_target_with_the_record_is_not_taken_while_another_has_fable_room() {
    exercise(&["other"], |f, ctx, start| {
        fable_record(f, "spare", start);
        let (live, table) = due(start);
        confirm_with(&table[1].1);
        assert_eq!(cycle(ctx, start, live, &table), CycleOutcome::Swapped);
        assert!(f.live_is("other"), "{}", f.log());
    });
}

#[test]
fn without_the_record_the_target_with_more_room_is_taken() {
    exercise(&["other"], |f, ctx, start| {
        let (live, table) = due(start);
        confirm_with(&table[0].1);
        assert_eq!(cycle(ctx, start, live, &table), CycleOutcome::Swapped);
        assert!(f.live_is("spare"), "{}", f.log());
    });
}

// --- (3): the end of a record ---------------------------------------------------------------

#[test]
fn a_record_whose_end_has_passed_no_longer_stands() {
    exercise(&["other"], |f, ctx, start| {
        record(f, "work", start, start + HOUR, true);
        let other = reading(start, 20.0, 60.0, &[(40.0, start + 2 * DAY)]);
        let table = [("other", other)];
        // At its end the login has Fable room again. (The ledger is pruned
        // on the real clock, as blocks are; `prune` is tested on its own.)
        let at = start + HOUR;
        let outcome = cycle(ctx, at, live_without_fable_week(at), &table);
        assert_ne!(outcome, CycleOutcome::Swapped);
        assert!(f.live_is("work"));
        assert!(!fable_spent(&decided_live()));
    });
}

#[test]
fn a_record_with_no_stated_reset_ends_when_a_later_reading_shows_a_fable_week() {
    exercise(&["other"], |f, ctx, start| {
        record(f, "work", start, start - 600 + 7 * DAY, false);
        let other = reading(start, 20.0, 60.0, &[(40.0, start + 2 * DAY)]);
        // This cycle's reading of `work` shows its Fable week with room.
        let live = reading(start, 45.0, 76.0, &[(30.0, start + 2 * DAY)]);
        let outcome = cycle(ctx, start, live, &[("other", other)]);
        assert_ne!(outcome, CycleOutcome::Swapped);
        assert!(f.live_is("work"));
        assert_eq!(records(f), 0);
        let line = msg::model_limit_week_seen(&name("work"), FABLE);
        assert_eq!(lines_with(&f.log(), &line).len(), 1, "{}", f.log());
    });
}

#[test]
fn a_record_with_a_stated_reset_stands_beside_a_fable_week_with_room() {
    exercise(&["other"], |f, ctx, start| {
        fable_record(f, "work", start);
        let other = reading(start, 20.0, 60.0, &[(40.0, start + 2 * DAY)]);
        confirm_with(&other);
        let live = reading(start, 45.0, 76.0, &[(30.0, start + 2 * DAY)]);
        let outcome = cycle(ctx, start, live, &[("other", other)]);
        assert_eq!(outcome, CycleOutcome::Swapped);
        assert!(f.live_is("other"));
        assert_eq!(records(f), 1);
    });
}

// --- (5): --overflow-ignores-model-week -----------------------------------------------------

/// A live plan login with room in its session and all-models week whose
/// only lack of room is its Fable record, a plan target without Fable room
/// and a credit login.
fn overflow_fleet(f: &Fleet, start: i64) -> (Probed, [(&'static str, Probed); 2]) {
    f.mark_overflow("credit");
    fable_record(f, "work", start);
    let live = reading(start, 18.0, 93.0, &[]);
    let table = [
        (
            "spare",
            reading(start, 0.0, 89.0, &[(100.0, start + 2 * DAY)]),
        ),
        ("credit", reading(start, 0.0, 0.0, &[])),
    ];
    (live, table)
}

#[test]
fn unset_the_record_enters_overflow_as_a_spent_fable_week_does() {
    exercise(&["credit"], |f, ctx, start| {
        let (live, table) = overflow_fleet(f, start);
        assert_eq!(cycle(ctx, start, live, &table), CycleOutcome::Swapped);
        assert!(f.live_is("credit"));
        assert!(overflow_in());
    });
}

#[test]
fn with_fable_named_the_record_alone_does_not_enter_overflow() {
    exercise(&["credit"], |f, ctx, start| {
        name_fable(ctx);
        let (live, table) = overflow_fleet(f, start);
        let outcome = cycle(ctx, start, live, &table);
        assert_ne!(outcome, CycleOutcome::Swapped);
        assert!(f.live_is("work"));
        assert!(!overflow_in());
        assert_eq!(decisions()[0], Decision::Stay);
        SCENARIO.with(|s| assert!(s.borrow().calls.is_empty()));
    });
}

#[test]
fn with_fable_named_a_due_move_takes_a_plan_login_lacking_only_fable_room() {
    exercise(&["credit"], |f, ctx, start| {
        name_fable(ctx);
        f.mark_overflow("credit");
        fable_record(f, "spare", start);
        let spare = reading(start, 10.0, 40.0, &[]);
        confirm_with(&spare);
        let live = reading(start, 99.0, 68.0, &[]);
        let table = [("spare", spare), ("credit", reading(start, 0.0, 0.0, &[]))];
        assert_eq!(cycle(ctx, start, live, &table), CycleOutcome::Swapped);
        assert!(f.live_is("spare"), "{}", f.log());
        assert!(!overflow_in());
    });
}

// --- What the watch keeps -------------------------------------------------------------------

#[test]
fn the_added_fable_week_is_not_kept_as_measured_evidence() {
    exercise(&["other"], |f, ctx, start| {
        fable_record(f, "work", start);
        let other = reading(start, 20.0, 60.0, &[(40.0, start + 2 * DAY)]);
        confirm_with(&other);
        cycle(
            ctx,
            start,
            live_without_fable_week(start),
            &[("other", other)],
        );
        assert!(fable_spent(&decided_live()), "the decision read it");
        let kept = ctx
            .stored
            .kept(&name("work"))
            .map(|(_, p)| p.windows.week_models.clone());
        assert!(kept.as_ref().is_none_or(|w| w.is_empty()), "{kept:?}");
        // The record itself is still in the ledger: it is the only place
        // the added week comes from.
        assert_eq!(records(f), 1);
    });
}
