//! Issue #3987, second cause: a plan login the cycle did not read, kept from
//! a stored reading whose week of a model the host uses is at 100% until a
//! reset still ahead, is not unknown room for the credit fallback.
//!
//! The replayed cycle: the live login read its all-models week at 100%
//! (no room, known), the plan login `spare` was kept from a reading about
//! 18 hours old with its session at 0% and its Fable week at 100%, and the
//! swap decision found no target. On main the hook wrote "the room of plan
//! login spare is unknown" and the host stayed. A login with no stored
//! reading stays unknown, and one whose Fable week has reset is not
//! taken as no room.

use super::super::cycle::{Mode, run_cycle};
use super::super::decide::{Decision, Probed, Reason};
use super::super::tests_issue_1804_cycle::{WORK, n};
use super::tests_issue_3867_cycle::{
    RESERVE, SPARE, decided, live_after, private_env, readings, room, spent, start, swapped_to,
};
use crate::commands::profile::auto_switch::kit::now;
use crate::commands::profile::usage_parse::UsageWindow;

/// The plan login's stored reading, 67287 seconds old: session 0%,
/// all-models week 60%, the Fable week at 100% until `fable_reset`.
fn stored(fable_reset: i64) -> Probed {
    let t = now();
    let mut p = room(0.0, 60.0);
    p.passive = true;
    p.observed_at = Some(t - 67_287);
    p.windows.week_models.push(UsageWindow {
        label: "Fable".into(),
        used_percentage: 100.0,
        resets_text: None,
        resets_at: Some(fable_reset),
        observed_at: Some(t - 67_287),
    });
    p
}

/// Runs the replayed cycle with `spare` as given; the decision and line.
fn replay(spare: Probed) -> (Decision, Option<String>, bool, Option<String>) {
    let (f, mut c) = start(Some(RESERVE));
    let _env = private_env(&f, &c);
    readings(&[
        (WORK, room(22.0, 100.0)),
        (SPARE, spare),
        (RESERVE, spent()),
    ]);
    run_cycle(&mut c, Mode::Watch).unwrap();
    let (d, line, on_credit) = decided();
    let _ = swapped_to(&f);
    (d, line, on_credit, live_after(&f))
}

fn unknown_line() -> String {
    format!("credit fallback {RESERVE} not taken: the room of plan login {SPARE} is unknown")
}

#[test]
fn a_stored_model_week_at_its_limit_is_not_unknown_room() {
    let _lock = crate::test_support::env_lock()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (d, line, on_credit, live) = replay(stored(now() + 3 * 86_400));
    let want = Decision::Swap {
        to: n(RESERVE),
        reason: Reason::CreditFallback,
    };
    assert_eq!(d, want, "{line:?}");
    assert!(on_credit, "{line:?}");
    assert_ne!(line.as_deref(), Some(unknown_line().as_str()));
    assert_eq!(live.as_deref(), Some(RESERVE));
}

/// No stored reading: the room stays unknown, as on main.
#[test]
fn no_stored_reading_stays_unknown() {
    let _lock = crate::test_support::env_lock()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (d, line, on_credit, live) = replay(Probed::failed());
    assert_eq!(d, Decision::Alert, "{line:?}");
    let l = line.as_deref().unwrap_or_default();
    assert!(l.starts_with(&unknown_line()), "{l}");
    assert!(!on_credit);
    assert_ne!(live.as_deref(), Some(RESERVE));
}

/// A stored Fable week whose reset has passed is not taken as no room: the
/// fallback is not taken (here the cycle itself moves to the plan login).
#[test]
fn a_reset_model_week_does_not_take_the_fallback() {
    let _lock = crate::test_support::env_lock()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (d, line, on_credit, live) = replay(stored(now() - 60));
    assert!(
        !matches!(
            d,
            Decision::Swap {
                reason: Reason::CreditFallback,
                ..
            }
        ),
        "{line:?}"
    );
    assert!(!on_credit, "{line:?}");
    assert_ne!(live.as_deref(), Some(RESERVE));
}
