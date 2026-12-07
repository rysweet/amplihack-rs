//! Issue #3689: a swap target's per-model week stored with no recorded login,
//! the week `profile usage` shows, reaches the cycle, the ranking and the
//! confirming reread, for threshold and failed-probe swaps. A spent model week
//! alone never moves the host onto overflow, and leaving overflow uses the
//! same test as entering it.

use super::super::cycle::CycleOutcome;
use super::super::decide::{Decision, Measured, Probed, Reason, target};
use super::tests_issue_3670::{SCENARIO, cycle, exercise, reading};
use crate::commands::profile::name::ProfileName;

/// At `--week-at` 98 and below `--target-week-max` 99, so the login is still
/// eligible and only its model week says it has no room.
const SPENT: f64 = 98.0;

fn swapped_to(name: &str) -> bool {
    SCENARIO.with(|s| {
        s.borrow()
            .decisions
            .iter()
            .any(|(_, d, _)| matches!(d, Decision::Swap { to, .. } if to.as_str() == name))
    })
}

#[test]
fn a_threshold_swap_does_not_take_a_target_whose_stored_model_week_is_spent() {
    exercise(&[], |f, ctx, start| {
        f.model_week_as("spare", SPENT, None);
        let aggregate = reading(start, 5.0, 60.0, &[]);
        SCENARIO.with(|s| s.borrow_mut().confirmation = Some(aggregate.clone()));
        let outcome = cycle(
            ctx,
            start,
            reading(start, 100.0, 80.0, &[]),
            &[("spare", aggregate)],
        );
        assert_ne!(outcome, CycleOutcome::Swapped);
        assert!(f.live_is("work"));
    });
}

#[test]
fn a_failed_probe_swap_does_not_take_a_target_whose_stored_model_week_is_spent() {
    exercise(&[], |f, ctx, start| {
        f.model_week_as("spare", SPENT, None);
        let aggregate = reading(start, 5.0, 60.0, &[]);
        SCENARIO.with(|s| s.borrow_mut().confirmation = Some(aggregate.clone()));
        // The failed-probe rule acts from the third failure on.
        for offset in 0..6 {
            let outcome = cycle(
                ctx,
                start + offset,
                Probed::failed(),
                &[("spare", aggregate.clone())],
            );
            assert_ne!(outcome, CycleOutcome::Swapped);
        }
        assert!(f.live_is("work"));
    });
}

#[test]
fn a_target_with_model_room_is_chosen_over_one_whose_stored_model_week_is_spent() {
    for failed_live in [false, true] {
        exercise(&["other"], |f, ctx, start| {
            f.model_week_as("spare", SPENT, None);
            f.model_week_as("other", 50.0, None);
            let aggregate = reading(start, 5.0, 60.0, &[]);
            SCENARIO.with(|s| s.borrow_mut().confirmation = Some(aggregate.clone()));
            let table = [
                ("spare", aggregate.clone()),
                ("other", reading(start, 40.0, 60.0, &[])),
            ];
            let mut outcome = CycleOutcome::Stayed;
            for offset in 0..6 {
                let live = if failed_live {
                    Probed::failed()
                } else {
                    reading(start, 100.0, 80.0, &[])
                };
                outcome = cycle(ctx, start + offset, live, &table);
                if outcome == CycleOutcome::Swapped {
                    break;
                }
            }
            assert_eq!(outcome, CycleOutcome::Swapped);
            assert!(f.live_is("other"));
            assert!(!swapped_to("spare"));
        });
    }
}

#[test]
fn a_model_spent_target_ranks_behind_a_target_past_the_session_threshold() {
    exercise(&["other"], |f, ctx, start| {
        f.model_week_as("spare", SPENT, None);
        let aggregate = reading(start, 5.0, 60.0, &[]);
        SCENARIO.with(|s| s.borrow_mut().confirmation = Some(aggregate.clone()));
        cycle(
            ctx,
            start,
            reading(start, 100.0, 80.0, &[]),
            &[
                ("spare", aggregate),
                ("other", reading(start, 96.0, 60.0, &[])),
            ],
        );
        SCENARIO.with(|s| {
            let scene = s.borrow();
            assert!(
                matches!(&scene.decisions[0].1, Decision::Swap { to, .. } if to.as_str() == "other"),
                "{:?}",
                scene.decisions[0].1
            );
        });
    });
}

#[test]
fn the_ranking_puts_model_room_before_the_session_tier() {
    exercise(&[], |_, ctx, start| {
        let spent = Measured::new(
            ProfileName::parse("spent").unwrap(),
            &reading(start, 5.0, 60.0, &[(SPENT, start + 60)]),
        );
        let roomy = Measured::new(
            ProfileName::parse("roomy").unwrap(),
            &reading(start, 96.0, 60.0, &[(50.0, start + 60)]),
        );
        let candidates = [spent, roomy];
        let ranked = target::ranked(&ctx.settings, &candidates, 0);
        let names: Vec<&str> = ranked.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["roomy", "spent"]);
    });
}

#[test]
fn a_target_is_still_selected_when_no_target_has_model_room() {
    exercise(&["other"], |f, ctx, start| {
        f.model_week_as("spare", SPENT, None);
        f.model_week_as("other", SPENT, None);
        let aggregate = reading(start, 5.0, 60.0, &[]);
        SCENARIO.with(|s| s.borrow_mut().confirmation = Some(aggregate.clone()));
        cycle(
            ctx,
            start,
            reading(start, 100.0, 80.0, &[]),
            &[("spare", aggregate.clone()), ("other", aggregate)],
        );
        SCENARIO.with(|s| {
            let scene = s.borrow();
            assert!(
                matches!(&scene.decisions[0].1, Decision::Swap { .. }),
                "{:?}",
                scene.decisions[0].1
            );
        });
    });
}

#[test]
fn a_stored_model_week_recorded_for_another_login_is_ignored() {
    exercise(&[], |f, ctx, start| {
        f.model_week_as("spare", SPENT, Some([7; 32]));
        let aggregate = reading(start, 5.0, 60.0, &[]);
        SCENARIO.with(|s| s.borrow_mut().confirmation = Some(aggregate.clone()));
        assert_eq!(
            cycle(
                ctx,
                start,
                reading(start, 100.0, 80.0, &[]),
                &[("spare", aggregate)],
            ),
            CycleOutcome::Swapped
        );
        assert!(f.live_is("spare"));
    });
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

/// A live login whose only spent window is a model week, with room on its
/// all-models week and session, and a plan login spent on the same model.
fn model_spent_live(start: i64) -> Probed {
    reading(start, 18.0, 93.0, &[(100.0, start + 60)])
}

#[test]
fn a_spent_model_week_alone_does_not_enter_overflow() {
    exercise(&["credit"], |f, ctx, start| {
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
fn a_spent_model_week_moves_to_a_plan_login_with_room_for_the_model() {
    exercise(&["credit", "other"], |f, ctx, start| {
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
fn a_spent_model_week_does_not_move_to_a_target_past_the_week_threshold() {
    exercise(&["credit", "other"], |f, ctx, start| {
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

#[test]
fn a_spent_all_models_week_with_no_plan_room_still_enters_overflow() {
    exercise(&["credit"], |f, ctx, start| {
        f.mark_overflow("credit");
        let live = reading(start, 18.0, 99.5, &[(100.0, start + 60)]);
        let table = [
            ("spare", reading(start, 0.0, 89.0, &[(100.0, start + 120)])),
            ("credit", reading(start, 0.0, 0.0, &[])),
        ];
        assert_eq!(cycle(ctx, start, live, &table), CycleOutcome::Swapped);
        assert!(f.live_is("credit"));
        assert!(overflow_in());
    });
}

#[test]
fn an_overflow_host_returns_to_a_plan_login_whose_only_spent_week_is_a_model_week() {
    exercise(&[], |f, ctx, start| {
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
    let unknown = [busy.clone(), odd.clone()];
    let lines = [
        msg::onto_overflow_near(&to, (None, &[], &unknown)),
        msg::stay_on_overflow_near(&to, (None, &[], &unknown)),
        msg::per_token_reason(&to, 1, None, &[&busy, &odd], msg::CheckNote::Credit),
    ];
    for line in lines {
        assert!(line.contains("busy") && line.contains("odd"), "{line}");
    }
}
