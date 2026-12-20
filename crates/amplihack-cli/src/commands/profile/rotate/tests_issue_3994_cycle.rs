//! Issue #3994 (a) with no block (#3997): a step stopped by a session or
//! weekly limit message that names no model, on a plan login, with its own
//! model known, does not lose the limit when the next reading shows both
//! windows below 100%. The step hands the rotator its one-time limit event
//! and, with it, the #3706 record of a limit on its model. The next cycle
//! counts the login as having no room for that cycle only, writes the
//! record, and moves to a plan login with room for the model. Nothing that
//! keeps the whole login out is stored.
//!
//! Each test hands the stop on with the real step writer
//! (`step_block::spend::note_on_login`) under the fixture's own rotate
//! state, then runs the real `run_cycle` on the shared scenario fixture: a
//! private HOME and profile root in a temporary folder, `work` live, and
//! scripted readings on a synthetic clock. The tests assert on decisions,
//! the live login, the ledger, the hand-off folder and the number of lines.
//! Logins are generic names. Wired from `observe.rs`.

use super::super::cycle::CycleOutcome;
use super::super::decide::Probed;
use super::super::decide::target_seen::tests_issue_2910_fixture::{Fleet, lines_with, name};
use super::super::log::msg;
use super::super::settings::HostModels;
use super::super::spend_blocks::WEEK_LIMIT;
use super::super::step_block::handoff;
use super::super::step_block::spend::note_on_login;
use super::tests_issue_3670::{SCENARIO, cycle, exercise, reading};
use crate::commands::recipe::run::limit_patterns::LimitKind;
use amplihack_utils::limit_model::LimitModel;
use std::cell::Cell;

const DAY: i64 = 86_400;
const FABLE: LimitModel = LimitModel::Fable;

/// The step's stop: ten minutes before `start`, a weekly limit naming no
/// model, stating a reset three days after `start`.
fn stop_at(start: i64) -> (i64, i64) {
    (start - 600, start + 3 * DAY)
}

/// Hands on the step's stop on `who` for a weekly limit naming no model,
/// the step's own model being `model`, and returns how often the step's
/// model was asked for.
fn step_stop(f: &Fleet, who: &str, start: i64, model: Option<LimitModel>) -> u32 {
    step_stop_as(f, who, start, model, (LimitKind::Weekly, None))
}

fn step_stop_as(
    f: &Fleet,
    who: &str,
    start: i64,
    model: Option<LimitModel>,
    window: (LimitKind, Option<LimitKind>),
) -> u32 {
    let mut l = f.e.rs.load_ledger().unwrap().unwrap();
    if l.live.is_none() {
        l.live = Some("work".into());
        f.e.rs.save_ledger(&l).unwrap();
    }
    let asked = Cell::new(0);
    let (at, until) = stop_at(start);
    let step = || {
        asked.set(asked.get() + 1);
        model
    };
    note_on_login(&f.e.root, &name(who), at, Some(until), window, step);
    asked.get()
}

fn confirm_with(p: &Probed) {
    SCENARIO.with(|s| s.borrow_mut().confirmation = Some(p.clone()));
}

/// The issue's reading: `work` shows a low session and week at 55%, with no
/// Fable week at all. `spare` has no Fable room; `other` has.
fn readings(start: i64) -> (Probed, [(&'static str, Probed); 2]) {
    let live = reading(start, 10.0, 55.0, &[]);
    let table = [
        (
            "spare",
            reading(start, 20.0, 40.0, &[(100.0, start + 2 * DAY)]),
        ),
        (
            "other",
            reading(start, 20.0, 60.0, &[(40.0, start + 2 * DAY)]),
        ),
    ];
    (live, table)
}

fn waiting(f: &Fleet) -> usize {
    handoff::pending(&f.e.rs).len()
}

#[test]
fn t_a_a_weekly_stop_naming_no_model_on_fable_moves_and_keeps_the_record() {
    exercise(&["other"], |f, ctx, start| {
        assert_eq!(step_stop(f, "work", start, Some(FABLE)), 1);
        let (at, until) = stop_at(start);
        // The step stores nothing: an event and a model record wait in the
        // hand-off folder for the next cycle.
        assert_eq!(waiting(f), 2, "{}", f.log());
        let l = f.e.rs.load_ledger().unwrap().unwrap();
        assert_eq!(l.model_limits.len(), 0);

        let (live, table) = readings(start);
        confirm_with(&table[1].1);
        let outcome = cycle(ctx, start, live, &table);
        assert_eq!(outcome, CycleOutcome::Swapped, "{}", f.log());
        assert!(f.live_is("other"), "{}", f.log());

        // The cycle wrote the #3706 record as #3995's would be, with the
        // stop's own time and the stated reset, and removed both files.
        let l = f.e.rs.load_ledger().unwrap().unwrap();
        let rec = l.model_limits.get("work", FABLE);
        let rec = rec.unwrap_or_else(|| panic!("{l:?}\n{}", f.log()));
        assert_eq!((rec.at, rec.until), (at, until));
        assert!(rec.stated && !rec.credit);
        assert_eq!(waiting(f), 0);
        let log = f.log();
        let event = msg::limit_event(&name("work"), WEEK_LIMIT);
        assert_eq!(lines_with(&log, &event).len(), 1, "{log}");
        let record = msg::handed_on_model_limit(&name("work"), FABLE, until);
        assert_eq!(lines_with(&log, &record).len(), 1, "{log}");
    });
}

#[test]
fn the_event_is_read_by_one_cycle_and_the_record_outlasts_it() {
    exercise(&["other"], |f, ctx, start| {
        step_stop(f, "work", start, Some(FABLE));
        let (live, table) = readings(start);
        confirm_with(&table[1].1);
        assert_eq!(cycle(ctx, start, live, &table), CycleOutcome::Swapped);
        // The next cycle reads no event. `other` has room, so it stays, and
        // the record on `work` still stands.
        let later = start + 600;
        let live = reading(later, 20.0, 60.0, &[(40.0, later + 2 * DAY)]);
        let table = [
            ("spare", reading(later, 20.0, 40.0, &[(100.0, later + DAY)])),
            ("work", reading(later, 10.0, 55.0, &[])),
        ];
        let outcome = cycle(ctx, later, live, &table);
        assert_ne!(outcome, CycleOutcome::Swapped, "{}", f.log());
        assert!(f.live_is("other"));
        let log = f.log();
        let event = msg::limit_event(&name("work"), WEEK_LIMIT);
        assert_eq!(lines_with(&log, &event).len(), 1, "{log}");
        let l = f.e.rs.load_ledger().unwrap().unwrap();
        assert!(l.model_limits.get("work", FABLE).is_some(), "{log}");
    });
}

#[test]
fn t_a_twin_with_the_model_unknown_the_event_alone_is_handed_on() {
    exercise(&["other"], |f, ctx, start| {
        assert_eq!(step_stop(f, "work", start, None), 1);
        assert_eq!(waiting(f), 1);
        let (live, table) = readings(start);
        confirm_with(&table[1].1);
        let outcome = cycle(ctx, start, live, &table);
        // The event moves off `work` once, as for any limit naming no model.
        assert_eq!(outcome, CycleOutcome::Swapped, "{}", f.log());
        let l = f.e.rs.load_ledger().unwrap().unwrap();
        assert_eq!(l.model_limits.len(), 0);
        assert_eq!(waiting(f), 0);
    });
}

#[test]
fn a_full_week_reading_moves_as_before_and_the_record_is_still_written() {
    exercise(&["other"], |f, ctx, start| {
        step_stop(f, "work", start, Some(FABLE));
        let live = reading(start, 10.0, 100.0, &[]);
        let (_, table) = readings(start);
        confirm_with(&table[1].1);
        cycle(ctx, start, live, &table);
        assert!(f.live_is("other"), "{}", f.log());
        let l = f.e.rs.load_ledger().unwrap().unwrap();
        assert_eq!(l.model_limits.len(), 1);
    });
}

#[test]
fn a_model_the_host_does_not_count_is_recorded_and_moves_nothing_on_its_own() {
    exercise(&["other"], |f, ctx, start| {
        ctx.settings.models = HostModels::of(&[LimitModel::Opus]);
        step_stop(f, "work", start, Some(FABLE));
        let (live, table) = readings(start);
        confirm_with(&table[1].1);
        // The event moves off `work` for this cycle. The record is kept, and
        // the host does not count Fable, so later cycles decide without it.
        assert_eq!(cycle(ctx, start, live, &table), CycleOutcome::Swapped);
        let l = f.e.rs.load_ledger().unwrap().unwrap();
        assert!(l.model_limits.get("work", FABLE).is_some());
    });
}

#[test]
fn a_stop_with_no_stated_reset_hands_on_the_event_alone() {
    exercise(&["other"], |f, _ctx, start| {
        let mut l = f.e.rs.load_ledger().unwrap().unwrap();
        l.live = Some("work".into());
        f.e.rs.save_ledger(&l).unwrap();
        let window = (LimitKind::Weekly, None);
        note_on_login(&f.e.root, &name("work"), start - 600, None, window, || {
            Some(FABLE)
        });
        assert_eq!(waiting(f), 1);
    });
}

#[test]
fn a_credit_login_hands_on_no_record_and_the_step_model_is_not_read() {
    exercise(&["other"], |f, _ctx, start| {
        f.mark_overflow("work");
        assert_eq!(step_stop(f, "work", start, Some(FABLE)), 0);
        let l = f.e.rs.load_ledger().unwrap().unwrap();
        assert_eq!(l.model_limits.len(), 0);
    });
}

#[test]
fn a_spend_stop_stating_a_week_hands_on_its_event_with_no_record() {
    exercise(&["other"], |f, _ctx, start| {
        let window = (LimitKind::Spend, Some(LimitKind::Weekly));
        let asked = step_stop_as(f, "work", start, None, window);
        assert_eq!(asked, 0, "the step's model is not read for this stop");
        assert_eq!(waiting(f), 1);
        let l = f.e.rs.load_ledger().unwrap().unwrap();
        assert_eq!(l.model_limits.len(), 0);
    });
}
