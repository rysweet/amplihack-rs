//! Issue #3689: a swap target's per-model week stored with no recorded login,
//! the week `profile usage` shows, reaches the cycle, the ranking and the
//! confirming reread, for threshold and failed-probe swaps. The overflow rules
//! for a spent model week are in `tests_issue_3689_overflow`.

use super::super::cycle::CycleOutcome;
use super::super::decide::{Decision, Measured, Probed, target};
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

/// Issue #1906 changed this expectation (11 December 00:29Z case): the target
/// past the session threshold (`other`, 96%) has no session room, so a move
/// off the full live login never takes it, though it would rank first. The
/// model-spent target with session room (`spare`) is taken. The ranking of
/// model room before the session tier is pinned by
/// `the_ranking_puts_model_room_before_the_session_tier`.
#[test]
fn a_target_past_the_session_threshold_is_held_back_before_a_model_spent_target() {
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
                matches!(&scene.decisions[0].1, Decision::Swap { to, .. } if to.as_str() == "spare"),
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
        let ranked = target::ranked(&ctx.settings, &candidates, 0, start);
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
