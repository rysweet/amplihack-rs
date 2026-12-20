//! Issue #3994 (a): a step stopped by a session or weekly limit message that
//! names no model, on a plan login, with its own model known, does not lose
//! the limit when the next reading shows both windows below 100%. The block
//! it writes states its model, and the reading that ends the block leaves
//! the #3706 record for that model in its place, so the same cycle moves to
//! a plan login with room for the model.
//!
//! Each test writes the step's block with the real step writer
//! (`step_block::spend::note_on_login`) into the fixture's own rotate
//! ledger, then runs the real `run_cycle` on the shared scenario fixture: a
//! private HOME and profile root in a temporary folder, `work` live, and
//! scripted readings on a synthetic clock. The tests assert on decisions,
//! the live login, the ledger and the number of lines. Logins are generic
//! names. Wired from `observe.rs`.

use super::super::cycle::CycleOutcome;
use super::super::decide::target_seen::tests_issue_2910_fixture::{Fleet, lines_with, name};
use super::super::decide::{Decision, Probed};
use super::super::ledger::OverflowBlock;
use super::super::ledger::model_limit::{self, ModelLimit};
use super::super::log::msg;
use super::super::settings::HostModels;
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

/// Writes the step's block on `who` for a weekly stop naming no model, the
/// step's own model being `model`, and returns how often the step's model
/// was asked for.
fn step_stop(f: &Fleet, who: &str, start: i64, model: Option<LimitModel>) -> u32 {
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
    note_on_login(
        &f.e.root,
        &name(who),
        at,
        Some(until),
        (LimitKind::Weekly, None),
        step,
    );
    asked.get()
}

fn block(f: &Fleet, who: &str) -> Option<OverflowBlock> {
    let l = f.e.rs.load_ledger().unwrap().unwrap();
    l.overflow_blocked.get(who).cloned()
}

fn decisions() -> Vec<Decision> {
    SCENARIO.with(|s| s.borrow().decisions.iter().map(|d| d.1.clone()).collect())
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

#[test]
fn t_a_a_weekly_stop_naming_no_model_on_fable_moves_once_a_reading_shows_room() {
    exercise(&["other"], |f, ctx, start| {
        assert_eq!(step_stop(f, "work", start, Some(FABLE)), 1);
        let (at, until) = stop_at(start);
        // The block is today's, with its end and reason, and states Fable.
        let b = block(f, "work").expect("the step's block");
        assert_eq!((b.at, b.until), (at, until));
        assert_eq!(b.model.as_deref(), Some("Fable"));
        assert_eq!(b.kind.as_deref(), Some("week_limit"));
        assert_eq!(b.reason, "spend_limit");

        let (live, table) = readings(start);
        confirm_with(&table[1].1);
        let outcome = cycle(ctx, start, live, &table);
        assert_eq!(outcome, CycleOutcome::Swapped, "{}", f.log());
        assert!(f.live_is("other"), "{}", f.log());

        // The ledger holds the #3706 record with the block's end, and no
        // standing block.
        let l = f.e.rs.load_ledger().unwrap().unwrap();
        let rec = l.model_limits.get("work", FABLE);
        let rec = rec.unwrap_or_else(|| panic!("{l:?}\n{}", f.log()));
        assert_eq!((rec.at, rec.until), (at, until));
        assert!(rec.stated && !rec.credit);
        assert!(rec.until <= b.until);
        let standing = l.overflow_blocked.get("work");
        assert!(standing.is_none_or(|b| b.until <= start), "{standing:?}");
        // One line names the login and the model.
        let line = msg::block_left_model_limit(&name("work"), FABLE, until);
        assert_eq!(lines_with(&f.log(), &line).len(), 1, "{}", f.log());
    });
}

#[test]
fn t_a_twin_with_the_model_unknown_the_block_is_as_before_and_nothing_is_left() {
    exercise(&["other"], |f, ctx, start| {
        assert_eq!(step_stop(f, "work", start, None), 1);
        let (at, until) = stop_at(start);
        let b = block(f, "work").expect("the step's block");
        assert_eq!((b.at, b.until), (at, until));
        let json = serde_json::to_value(&b).unwrap();
        let mut keys: Vec<&str> = json
            .as_object()
            .unwrap()
            .keys()
            .map(|k| k.as_str())
            .collect();
        keys.sort_unstable();
        assert_eq!(keys, ["at", "kind", "reason", "until"]);

        let (live, table) = readings(start);
        let outcome = cycle(ctx, start, live, &table);
        assert_ne!(outcome, CycleOutcome::Swapped, "{}", f.log());
        assert!(f.live_is("work"));
        assert_eq!(decisions()[0], Decision::Stay);
        let l = f.e.rs.load_ledger().unwrap().unwrap();
        assert_eq!(l.model_limits.len(), 0);
        let standing = l.overflow_blocked.get("work");
        assert!(standing.is_none_or(|b| b.until <= start), "{standing:?}");
    });
}

#[test]
fn a_fable_stop_on_a_login_whose_block_stands_keeps_its_model_and_moves() {
    // A first step, its model unknown, blocks `work` with no model. A second
    // step on Fable meets the same stop a moment later and finds that block
    // standing. Its model is kept as the record its block would have left,
    // so the next reading moves off `work` for Fable, as it does when a busy
    // rotator is handed the same stop. The record holds Fable only: the
    // reading shows room, so the first block ends as it does on main, and
    // `work` is back for every other model.
    exercise(&["other"], |f, ctx, start| {
        step_stop(f, "work", start, None);
        assert_eq!(step_stop(f, "work", start, Some(FABLE)), 1);
        let (at, until) = stop_at(start);
        let b = block(f, "work").expect("the first step's block");
        assert_eq!(b.model, None, "the standing block is kept as it is");
        let rec = f.e.rs.load_ledger().unwrap().unwrap();
        let rec = *rec.model_limits.get("work", FABLE).expect("the record");
        assert_eq!(
            (rec.at, rec.until, rec.stated, rec.credit),
            (at, until, true, false)
        );
        let line = msg::step_model_limit(&name("work"), FABLE, until);
        assert_eq!(lines_with(&f.log(), &line).len(), 1, "{}", f.log());

        let (live, table) = readings(start);
        confirm_with(&table[1].1);
        let outcome = cycle(ctx, start, live, &table);
        assert_eq!(outcome, CycleOutcome::Swapped, "{}", f.log());
        assert!(f.live_is("other"), "{}", f.log());
        // The record is set aside when the block's room test reads `work`
        // (`block_model::without_stated_since`), so the 55% reading ends the
        // block, and the record alone stays, to its stated reset.
        let l = f.e.rs.load_ledger().unwrap().unwrap();
        let standing = l.overflow_blocked.get("work");
        assert!(
            standing.is_none_or(|b| b.until <= start),
            "{standing:?}\n{}",
            f.log()
        );
        let ended = msg::block_room_seen(&name("work"));
        assert_eq!(lines_with(&f.log(), &ended).len(), 1, "{}", f.log());
        let kept = l.model_limits.get("work", FABLE).expect("the record stays");
        assert_eq!((kept.at, kept.until), (at, until));
    });
}

#[test]
fn a_stated_record_older_than_the_block_still_counts_in_its_room_test() {
    // A Fable record written before a model-less block is not what a later
    // step stated beside that block, so it is read as before (#3706): the
    // full Fable week it presents keeps the block standing, as on main.
    exercise(&["other"], |f, ctx, start| {
        let (at, until) = stop_at(start);
        let mut l = f.e.rs.load_ledger().unwrap().unwrap();
        let rec = ModelLimit {
            at: at - 60,
            until,
            stated: true,
            credit: false,
        };
        assert_eq!(
            model_limit::insert(&mut l, &name("work"), FABLE, rec, start),
            Ok(true)
        );
        f.e.rs.save_ledger(&l).unwrap();
        step_stop(f, "work", start, None);
        assert_eq!(block(f, "work").map(|b| b.at), Some(at));
        let (live, table) = readings(start);
        confirm_with(&table[1].1);
        cycle(ctx, start, live, &table);
        let l = f.e.rs.load_ledger().unwrap().unwrap();
        let standing = l.overflow_blocked.get("work").expect("the block");
        assert_eq!((standing.at, standing.until), (at, until), "{}", f.log());
    });
}

#[test]
fn a_model_the_host_does_not_count_does_not_move_it() {
    exercise(&["other"], |f, ctx, start| {
        ctx.settings.models = HostModels::of(&[LimitModel::Opus]);
        step_stop(f, "work", start, Some(FABLE));
        let (live, table) = readings(start);
        let outcome = cycle(ctx, start, live, &table);
        assert_ne!(outcome, CycleOutcome::Swapped, "{}", f.log());
        assert!(f.live_is("work"));
        assert_eq!(decisions()[0], Decision::Stay);
    });
}

#[test]
fn a_block_that_no_reading_ends_leaves_no_record() {
    exercise(&["other"], |f, ctx, start| {
        step_stop(f, "work", start, Some(FABLE));
        // The week is still full: the block stands, and the login has no
        // room at all, as before.
        let live = reading(start, 10.0, 100.0, &[]);
        let (_, table) = readings(start);
        confirm_with(&table[1].1);
        cycle(ctx, start, live, &table);
        let l = f.e.rs.load_ledger().unwrap().unwrap();
        assert_eq!(l.model_limits.len(), 0);
        assert!(
            l.overflow_blocked
                .get("work")
                .is_some_and(|b| b.until > start)
        );
    });
}

#[test]
fn a_credit_login_keeps_its_block_and_the_step_model_is_not_read() {
    exercise(&["other"], |f, _ctx, start| {
        f.mark_overflow("work");
        assert_eq!(step_stop(f, "work", start, Some(FABLE)), 0);
        let b = block(f, "work").expect("the step's block");
        assert_eq!(b.model, None);
    });
}

#[test]
fn a_spend_stop_stating_a_week_keeps_its_block_with_no_model() {
    exercise(&["other"], |f, _ctx, start| {
        let mut l = f.e.rs.load_ledger().unwrap().unwrap();
        l.live = Some("work".into());
        f.e.rs.save_ledger(&l).unwrap();
        let (at, until) = stop_at(start);
        let window = (LimitKind::Spend, Some(LimitKind::Weekly));
        note_on_login(&f.e.root, &name("work"), at, Some(until), window, || {
            panic!("the step's model is not read for a spend stop stating a window")
        });
        let b = block(f, "work").expect("the step's block");
        assert_eq!(b.model, None);
        let l = f.e.rs.load_ledger().unwrap().unwrap();
        assert_eq!(l.model_limits.len(), 0);
    });
}
