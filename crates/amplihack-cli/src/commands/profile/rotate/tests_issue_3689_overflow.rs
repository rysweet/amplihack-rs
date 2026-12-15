//! Issue #3689: overflow and a spent per-model week. With no model named by
//! `--overflow-ignores-model-week`, overflow is entered and left as before,
//! with every per-model week counted. With a model named, a spent week of
//! that model alone never moves the host onto overflow while the live
//! session and all-models week have room, a due move takes a plan target
//! that lacks room only for that model ahead of overflow, and leaving
//! overflow uses the same test as entering it.

use super::super::cycle::{Ctx, CycleOutcome};
use super::super::decide::{Decision, Probed, Reason};
use super::super::settings::ModelSet;
use super::tests_issue_3670::{SCENARIO, cycle, exercise, reading};
use crate::commands::profile::name::ProfileName;

fn name_fable(ctx: &mut Ctx) {
    ctx.settings.overflow_ignores_model_week = ModelSet::of(&["fable"]);
}

/// The first decision of the cycle.
fn first_decision() -> Decision {
    SCENARIO.with(|s| s.borrow().decisions[0].1.clone())
}

fn overflow_in() -> bool {
    SCENARIO.with(|s| {
        s.borrow().decisions.iter().any(|(_, d, _)| {
            matches!(
                d,
                Decision::Swap {
                    reason: Reason::OverflowIn,
                    ..
                }
            )
        })
    })
}

/// A live login whose only spent window is its Fable week, with room on its
/// all-models week and session.
fn model_spent_live(start: i64) -> Probed {
    reading(start, 18.0, 93.0, &[(100.0, start + 60)])
}

/// A live login whose session is spent, so a move is due, and a fleet whose
/// plan targets have session and all-models room but a spent Fable week.
fn due_move_fleet(start: i64) -> (Probed, [(&'static str, Probed); 3]) {
    let live = reading(start, 99.0, 68.0, &[]);
    let table = [
        ("spare", reading(start, 45.0, 60.0, &[(100.0, start + 120)])),
        ("other", reading(start, 10.0, 30.0, &[(100.0, start + 120)])),
        ("credit", reading(start, 0.0, 0.0, &[])),
    ];
    (live, table)
}

#[test]
fn unset_a_spent_live_model_week_enters_overflow_as_before() {
    exercise(&["credit"], |f, ctx, start| {
        f.mark_overflow("credit");
        let table = [
            ("spare", reading(start, 0.0, 89.0, &[(100.0, start + 120)])),
            ("credit", reading(start, 0.0, 0.0, &[])),
        ];
        let outcome = cycle(ctx, start, model_spent_live(start), &table);
        assert_eq!(outcome, CycleOutcome::Swapped);
        assert!(f.live_is("credit"));
        assert!(overflow_in());
    });
}

#[test]
fn a_named_spent_model_week_alone_does_not_enter_overflow() {
    exercise(&["credit"], |f, ctx, start| {
        name_fable(ctx);
        f.mark_overflow("credit");
        let table = [
            ("spare", reading(start, 0.0, 89.0, &[(100.0, start + 120)])),
            ("credit", reading(start, 0.0, 0.0, &[])),
        ];
        let outcome = cycle(ctx, start, model_spent_live(start), &table);
        assert_ne!(outcome, CycleOutcome::Swapped);
        assert!(f.live_is("work"));
        assert!(!overflow_in());
        assert_eq!(first_decision(), Decision::Stay);
        SCENARIO.with(|s| assert!(s.borrow().calls.is_empty()));
        // One line records the declined entry and names the model.
        let named = f
            .log()
            .lines()
            .filter(|l| l.contains("Fable") && l.contains("overflow"))
            .count();
        assert_eq!(named, 1, "{}", f.log());
    });
}

#[test]
fn a_spent_model_week_of_a_model_not_named_still_enters_overflow() {
    exercise(&["credit"], |f, ctx, start| {
        ctx.settings.overflow_ignores_model_week = ModelSet::of(&["Sonnet"]);
        f.mark_overflow("credit");
        let table = [
            ("spare", reading(start, 0.0, 89.0, &[(100.0, start + 120)])),
            ("credit", reading(start, 0.0, 0.0, &[])),
        ];
        let outcome = cycle(ctx, start, model_spent_live(start), &table);
        assert_eq!(outcome, CycleOutcome::Swapped);
        assert!(f.live_is("credit"));
        assert!(overflow_in());
    });
}

#[test]
fn a_named_spent_model_week_moves_to_a_plan_login_with_room_for_the_model() {
    exercise(&["credit", "other"], |f, ctx, start| {
        name_fable(ctx);
        f.mark_overflow("credit");
        let other = reading(start, 10.0, 50.0, &[(40.0, start + 120)]);
        SCENARIO.with(|s| s.borrow_mut().confirmation = Some(other.clone()));
        let table = [
            ("spare", reading(start, 0.0, 89.0, &[(100.0, start + 120)])),
            ("other", other),
            ("credit", reading(start, 0.0, 0.0, &[])),
        ];
        let outcome = cycle(ctx, start, model_spent_live(start), &table);
        assert_eq!(outcome, CycleOutcome::Swapped);
        assert!(f.live_is("other"));
        assert!(!overflow_in());
    });
}

#[test]
fn a_named_spent_model_week_does_not_move_to_a_target_past_the_week_threshold() {
    exercise(&["credit", "other"], |f, ctx, start| {
        name_fable(ctx);
        f.mark_overflow("credit");
        // Room for the model, but its all-models week is at --week-at (98).
        let other = reading(start, 10.0, 98.5, &[(40.0, start + 120)]);
        SCENARIO.with(|s| s.borrow_mut().confirmation = Some(other.clone()));
        let table = [
            ("spare", reading(start, 0.0, 89.0, &[(100.0, start + 120)])),
            ("other", other),
            ("credit", reading(start, 0.0, 0.0, &[])),
        ];
        let outcome = cycle(ctx, start, model_spent_live(start), &table);
        assert_ne!(outcome, CycleOutcome::Swapped);
        assert!(f.live_is("work"));
        assert!(!overflow_in());
    });
}

/// The live all-models week is spent (100%). Issue #3860 makes a live
/// all-models week above `--target-week-max` and below 100% with session
/// room weekly room that holds credits off; issue #3885 reads that test on
/// the session and all-models week alone when the only spent model week is
/// named, so 99.5% here would stay (see
/// `a_named_week_takes_no_credit_login_above_the_week_ceiling`).
#[test]
fn a_spent_all_models_week_with_no_plan_room_still_enters_overflow() {
    exercise(&["credit"], |f, ctx, start| {
        name_fable(ctx);
        f.mark_overflow("credit");
        let live = reading(start, 18.0, 100.0, &[(100.0, start + 60)]);
        // The only plan target has no session room.
        let spare = reading(start, 96.0, 89.0, &[(100.0, start + 120)]);
        let table = [("spare", spare), ("credit", reading(start, 0.0, 0.0, &[]))];
        assert_eq!(cycle(ctx, start, live, &table), CycleOutcome::Swapped);
        assert!(f.live_is("credit"));
        assert!(overflow_in());
    });
}

#[test]
fn unset_a_due_move_enters_overflow_although_a_target_lacks_only_a_model_week() {
    exercise(&["credit", "other"], |f, ctx, start| {
        f.mark_overflow("credit");
        let (live, table) = due_move_fleet(start);
        assert_eq!(cycle(ctx, start, live, &table), CycleOutcome::Swapped);
        assert!(f.live_is("credit"));
        assert!(overflow_in());
    });
}

#[test]
fn a_due_move_takes_the_plan_target_lacking_only_a_named_model_week_ahead_of_overflow() {
    exercise(&["credit", "other"], |f, ctx, start| {
        name_fable(ctx);
        f.mark_overflow("credit");
        let (live, table) = due_move_fleet(start);
        let best = table[1].1.clone();
        SCENARIO.with(|s| s.borrow_mut().confirmation = Some(best));
        assert_eq!(cycle(ctx, start, live, &table), CycleOutcome::Swapped);
        // The one with the most all-models room.
        assert!(f.live_is("other"));
        assert!(!overflow_in());
        SCENARIO.with(|s| assert!(s.borrow().calls.is_empty()));
    });
}

#[test]
fn a_due_move_with_no_plan_session_room_enters_overflow_with_a_model_named() {
    exercise(&["credit", "other"], |f, ctx, start| {
        name_fable(ctx);
        f.mark_overflow("credit");
        let live = reading(start, 99.0, 68.0, &[]);
        let table = [
            ("spare", reading(start, 96.0, 60.0, &[(100.0, start + 120)])),
            ("other", reading(start, 97.0, 30.0, &[(100.0, start + 120)])),
            ("credit", reading(start, 0.0, 0.0, &[])),
        ];
        assert_eq!(cycle(ctx, start, live, &table), CycleOutcome::Swapped);
        assert!(f.live_is("credit"));
        assert!(overflow_in());
    });
}

/// Issue #1906 (the maintainer's ruling of 11 December 01:37Z, rule 1): the
/// model-week way takes only a target with session room. With `--session-at
/// 95 --margin 3` and Fable named, live `work` at 99% of its session, and
/// the only plan target `spare` at 98% (or 94%) of its session with room on
/// its all-models week but a spent Fable week: `spare` is above 95 minus 3,
/// so the model-week way never takes it, and the due move goes to the
/// credit login under the overflow rules instead.
#[test]
fn the_model_week_way_never_takes_a_target_without_session_room() {
    for session in [98.0, 94.0] {
        exercise(&["credit"], |f, ctx, start| {
            name_fable(ctx);
            ctx.settings.margin = 3;
            f.mark_overflow("credit");
            let live = reading(start, 99.0, 68.0, &[]);
            let credit = reading(start, 0.0, 0.0, &[]);
            SCENARIO.with(|s| s.borrow_mut().confirmation = Some(credit.clone()));
            let table = [
                (
                    "spare",
                    reading(start, session, 30.0, &[(100.0, start + 120)]),
                ),
                ("credit", credit),
            ];
            assert_eq!(cycle(ctx, start, live, &table), CycleOutcome::Swapped);
            assert!(f.live_is("credit"), "spare at {session}: {}", f.log());
            assert!(overflow_in());
            let to_spare = SCENARIO.with(|s| {
                s.borrow().decisions.iter().any(
                    |(_, d, _)| matches!(d, Decision::Swap { to, .. } if to.as_str() == "spare"),
                )
            });
            assert!(!to_spare, "spare at {session}: {}", f.log());
        });
    }
}

#[test]
fn unset_an_overflow_host_stays_while_its_plan_login_has_a_spent_model_week() {
    exercise(&[], |f, ctx, start| {
        f.mark_overflow("work");
        let spare = reading(start, 10.0, 60.0, &[(100.0, start + 120)]);
        SCENARIO.with(|s| s.borrow_mut().confirmation = Some(spare.clone()));
        let live = reading(start, 10.0, 10.0, &[]);
        let outcome = cycle(ctx, start, live, &[("spare", spare)]);
        assert_ne!(outcome, CycleOutcome::Swapped);
        assert!(f.live_is("work"));
    });
}

#[test]
fn an_overflow_host_returns_to_a_plan_login_whose_only_spent_week_is_a_named_model_week() {
    exercise(&[], |f, ctx, start| {
        name_fable(ctx);
        f.mark_overflow("work");
        let spare = reading(start, 10.0, 60.0, &[(100.0, start + 120)]);
        SCENARIO.with(|s| s.borrow_mut().confirmation = Some(spare.clone()));
        let live = reading(start, 10.0, 10.0, &[]);
        assert_eq!(
            cycle(ctx, start, live, &[("spare", spare)]),
            CycleOutcome::Swapped
        );
        assert!(f.live_is("spare"));
        assert!(matches!(
            first_decision(),
            Decision::Swap {
                reason: Reason::OverflowOut,
                ..
            }
        ));
    });
}

#[test]
fn the_overflow_lines_name_each_login_counted_as_not_measured() {
    use super::super::log::msg;
    let (busy, odd) = (
        ProfileName::parse("busy").unwrap(),
        ProfileName::parse("odd").unwrap(),
    );
    let to = ProfileName::parse("credit").unwrap();
    let unknown = [busy.clone().into(), odd.clone().into()];
    let lines = [
        msg::onto_overflow_near(&to, (None, &[], &unknown)),
        msg::stay_on_credit(&to, false, (None, &[], &unknown)),
        msg::per_token_reason(&to, 1, None, &[&busy, &odd], msg::CheckNote::Credit),
    ];
    for line in lines {
        assert!(line.contains("busy") && line.contains("odd"), "{line}");
    }
}
