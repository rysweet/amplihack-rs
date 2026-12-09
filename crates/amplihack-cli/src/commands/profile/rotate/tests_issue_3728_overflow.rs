//! Issue #3728, points 1, 2 and 12, through the cycle: a move onto a credit
//! login applies the per-model week ceiling and the session line plan
//! targets meet, and a live credit login is judged each cycle as a plan
//! login is.
//!
//! Each test runs the real `run_cycle` of a watch on the `tests_issue_3670`
//! harness: a real profile root, ledger and swap under a temporary HOME, a
//! stand-in measurement that answers from the test's table, and a synthetic
//! clock. No login is read and no `claude` starts. The tests assert on the
//! outcome, the swap reason, which login is live and the ending of the swap
//! line; none compares a whole sentence.

use super::super::cycle::{Ctx, CycleOutcome};
use super::super::decide::target_seen::tests_issue_2910_fixture::Fleet;
use super::super::decide::{Decision, Probed, Reason};
use super::tests_issue_3670::{SCENARIO, cycle, exercise, reading};

/// The reasons of the swaps the cycles decided, in order.
fn swaps() -> Vec<Reason> {
    SCENARIO.with(|s| {
        s.borrow()
            .decisions
            .iter()
            .filter_map(|(_, d, _)| match d {
                Decision::Swap { reason, .. } => Some(*reason),
                _ => None,
            })
            .collect()
    })
}

/// A live plan login at its session limit and a plan login that is full.
fn plan_full(start: i64) -> (Probed, (&'static str, Probed)) {
    (
        reading(start, 99.0, 40.0, &[]),
        ("spare", reading(start, 100.0, 60.0, &[])),
    )
}

/// Moves the host onto `credit-b` from `work`, as the first event did, with
/// `credit-a` reading `models`.
fn onto_credit_b(ctx: &mut Ctx, start: i64, models: &[(f64, i64)]) {
    let (live, spare) = plan_full(start);
    let table = [
        spare,
        ("credit-a", reading(start, 25.0, 30.0, models)),
        ("credit-b", reading(start, 20.0, 30.0, &[])),
    ];
    assert_eq!(cycle(ctx, start, live, &table), CycleOutcome::Swapped);
}

#[test]
fn an_overflow_move_passes_over_a_credit_login_whose_model_week_is_spent() {
    exercise(&["credit-a", "credit-b"], |f, ctx, start| {
        f.mark_overflow("credit-a");
        f.mark_overflow("credit-b");
        onto_credit_b(ctx, start, &[(100.0, start + 600)]);
        assert!(f.live_is("credit-b"));
        assert_eq!(swaps(), vec![Reason::OverflowIn]);
    });
}

#[test]
fn no_overflow_move_when_every_credit_login_has_a_spent_model_week() {
    exercise(&["credit-a"], |f, ctx, start| {
        f.mark_overflow("credit-a");
        let (live, spare) = plan_full(start);
        let table = [
            spare,
            (
                "credit-a",
                reading(start, 25.0, 30.0, &[(100.0, start + 600)]),
            ),
        ];
        assert_ne!(cycle(ctx, start, live, &table), CycleOutcome::Swapped);
        assert!(f.live_is("work"));
        assert!(swaps().is_empty());
    });
}

#[test]
fn a_live_credit_login_at_its_session_limit_moves_to_a_credit_login_with_room() {
    exercise(&["credit-a", "credit-b"], |f, ctx, start| {
        f.mark_overflow("credit-b");
        f.mark_overflow("credit-a");
        onto_credit_b(ctx, start, &[]);
        let t = start + 60;
        let table = [
            ("spare", reading(t, 100.0, 60.0, &[])),
            ("work", reading(t, 100.0, 40.0, &[])),
            ("credit-a", reading(t, 10.0, 30.0, &[])),
        ];
        let live = reading(t, 96.0, 30.0, &[]);
        assert_eq!(cycle(ctx, t, live, &table), CycleOutcome::Swapped);
        assert!(f.live_is("credit-a"));
        assert_eq!(swaps(), vec![Reason::OverflowIn, Reason::OverflowIn]);
    });
}

#[test]
fn a_live_credit_login_with_a_spent_model_week_leaves_for_a_plan_login_with_more_room() {
    exercise(&["credit-b", "other"], |f, ctx, start| {
        f.mark_overflow("credit-b");
        let (live, spare) = plan_full(start);
        let table = [spare, ("credit-b", reading(start, 20.0, 30.0, &[]))];
        assert_eq!(cycle(ctx, start, live, &table), CycleOutcome::Swapped);
        let t = start + 60;
        let table = [
            ("spare", reading(t, 100.0, 60.0, &[])),
            ("work", reading(t, 100.0, 40.0, &[])),
            ("other", reading(t, 96.0, 60.0, &[])),
        ];
        let confirmation = Some(reading(t, 96.0, 60.0, &[]));
        SCENARIO.with(|s| s.borrow_mut().confirmation = confirmation);
        let live = reading(t, 40.0, 30.0, &[(100.0, t + 600)]);
        assert_eq!(cycle(ctx, t, live, &table), CycleOutcome::Swapped);
        assert!(f.live_is("other"));
        assert_eq!(swaps(), vec![Reason::OverflowIn, Reason::OverflowOut]);
        let lines = swap_lines(f);
        let last = lines.last().expect("a swap line");
        assert!(
            last.contains("plan target at or above --session-at"),
            "{last}"
        );
    });
}

#[test]
fn a_live_credit_login_below_its_thresholds_stays() {
    exercise(&["credit-a", "credit-b"], |f, ctx, start| {
        f.mark_overflow("credit-b");
        f.mark_overflow("credit-a");
        onto_credit_b(ctx, start, &[]);
        let t = start + 60;
        let table = [
            ("spare", reading(t, 100.0, 60.0, &[])),
            ("work", reading(t, 100.0, 40.0, &[])),
            ("credit-a", reading(t, 10.0, 30.0, &[])),
        ];
        let live = reading(t, 50.0, 30.0, &[]);
        assert_eq!(cycle(ctx, t, live, &table), CycleOutcome::Stayed);
        assert!(f.live_is("credit-b"));
    });
}

/// The ending of a swap line onto a credit login at or above `--session-at`.
const NO_ROOM_BELOW: &str =
    "; no login below --session-at had room; credit target at or above --session-at";

/// The swap lines of the rotate log.
fn swap_lines(f: &Fleet) -> Vec<String> {
    let log = f.log();
    let lines = log.lines().filter(|l| l.contains(" swap "));
    lines.map(String::from).collect()
}

/// Point 12: a credit target is judged by the session line. `credit-a`
/// comes first by tier at 95%, at `--session-at`; `credit-b` is at 40%.
/// The move takes `credit-b`, and its swap line has no fallback ending.
#[test]
fn an_overflow_move_takes_a_credit_login_below_the_session_line_over_one_at_it() {
    exercise(&["credit-a", "credit-b"], |f, ctx, start| {
        f.mark_overflow("credit-a");
        f.mark_overflow("credit-b");
        let (live, spare) = plan_full(start);
        let table = [
            spare,
            ("credit-a", reading(start, 95.0, 30.0, &[])),
            ("credit-b", reading(start, 40.0, 30.0, &[])),
        ];
        assert_eq!(cycle(ctx, start, live, &table), CycleOutcome::Swapped);
        assert!(f.live_is("credit-b"));
        assert_eq!(swaps(), vec![Reason::OverflowIn]);
        let lines = swap_lines(f);
        assert!(
            lines.iter().all(|l| !l.ends_with(NO_ROOM_BELOW)),
            "{lines:?}"
        );
    });
}

/// Point 12: with every credit login at or above `--session-at`, a live
/// plan login at 99% stays, since it is still eligible and costs nothing.
/// Once it is full and no plan login is eligible, the move takes the first
/// credit login by tier, and its swap line says that no login below the
/// line had room.
#[test]
fn a_credit_login_at_the_session_line_is_taken_only_when_no_login_is_below_it() {
    exercise(&["credit-a", "credit-b"], |f, ctx, start| {
        f.mark_overflow("credit-a");
        f.mark_overflow("credit-b");
        let (live, spare) = plan_full(start);
        let table = [
            spare,
            ("credit-a", reading(start, 96.0, 30.0, &[])),
            ("credit-b", reading(start, 97.0, 30.0, &[])),
        ];
        assert_eq!(cycle(ctx, start, live, &table), CycleOutcome::Stayed);
        assert!(f.live_is("work") && swaps().is_empty());
        let t = start + 60;
        let live = reading(t, 100.0, 40.0, &[]);
        assert_eq!(cycle(ctx, t, live, &table), CycleOutcome::Swapped);
        assert!(f.live_is("credit-a"));
        assert_eq!(swaps(), vec![Reason::OverflowIn]);
        let lines = swap_lines(f);
        let last = lines.last().expect("a swap line");
        assert!(
            last.contains("work->credit-a") && last.ends_with(NO_ROOM_BELOW),
            "{last}"
        );
    });
}

/// Point 12: a live credit login at 99%, past its session threshold, moves
/// to a credit login below `--session-at` before a plan login at 96%, though
/// the plan login has more room than it and costs nothing: a plan target
/// meets the same line.
#[test]
fn a_live_credit_login_at_a_threshold_takes_a_credit_login_below_the_line_first() {
    exercise(&["credit-a", "credit-b", "other"], |f, ctx, start| {
        f.mark_overflow("credit-b");
        f.mark_overflow("credit-a");
        onto_credit_b(ctx, start, &[]);
        let t = start + 60;
        let table = [
            ("spare", reading(t, 100.0, 60.0, &[])),
            ("work", reading(t, 100.0, 40.0, &[])),
            ("other", reading(t, 96.0, 20.0, &[])),
            ("credit-a", reading(t, 10.0, 30.0, &[])),
        ];
        let live = reading(t, 99.0, 30.0, &[]);
        assert_eq!(cycle(ctx, t, live, &table), CycleOutcome::Swapped);
        assert!(f.live_is("credit-a"));
        assert_eq!(swaps(), vec![Reason::OverflowIn, Reason::OverflowIn]);
    });
}

/// The `overflow: staying on` lines of the rotate log.
fn stay_lines(f: &Fleet) -> Vec<String> {
    let log = f.log();
    let lines = log.lines().filter(|l| l.contains("overflow: staying on"));
    lines.map(String::from).collect()
}

/// Scenario (f): every cycle that stays on a credit login writes one stay
/// line naming the login and why it stays, not only the first.
#[test]
fn each_cycle_that_stays_on_a_credit_login_writes_one_line_naming_why() {
    exercise(&["credit-a", "credit-b"], |f, ctx, start| {
        f.mark_overflow("credit-b");
        f.mark_overflow("credit-a");
        onto_credit_b(ctx, start, &[]);
        for i in 1..=3 {
            let t = start + 60 * i;
            let table = [
                ("spare", reading(t, 100.0, 60.0, &[])),
                ("work", reading(t, 100.0, 40.0, &[])),
                ("credit-a", reading(t, 10.0, 30.0, &[(100.0, t + 600)])),
            ];
            // Below its thresholds, then at its session threshold with the
            // other credit login's model week spent and no plan room.
            let session = if i < 3 { 50.0 } else { 96.0 };
            let live = reading(t, session, 30.0, &[]);
            assert_eq!(cycle(ctx, t, live, &table), CycleOutcome::Stayed);
            let lines = stay_lines(f);
            assert_eq!(lines.len(), i as usize, "one line per staying cycle");
            let last = lines.last().unwrap();
            assert!(last.contains("credit-b"), "{last}");
            let why = if i < 3 {
                "below its thresholds"
            } else {
                "no login with room"
            };
            assert!(last.contains(why), "{last}");
        }
        assert!(f.live_is("credit-b"));
    });
}
