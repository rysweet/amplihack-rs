//! Issue #3466 in real cycles: a plan login the target rule would never pick
//! (its week is above `--target-week-max`, or a limit event names it this
//! cycle) does not keep a marked overflow profile unused. Wired from `target_seen.rs`.
//!
//! The fleet, the stub measurement and the clock are in
//! `tests_issue_2910_fixture`: the real swap, ledger and log under a temporary
//! HOME and profile root, with the stand-in usage source. `work` is live.
//! `ceiling` is above the week ceiling at 0% of its session, `limited` has a
//! limit event each cycle reads (issue #3997) and reads below 100%, `full` is at 100% of its session and
//! `credits` is the overflow profile. The clock is set by the test, so
//! nothing sleeps.

use super::tests_issue_2910_fixture::{alerts, clock, fleet, reporter, run, set_clock};
use crate::commands::profile::rotate::cycle::CycleOutcome;
use crate::commands::profile::rotate::decide::{Probed, Reading, Win, Windows};

fn probe(session: f64, week: f64, session_reset: Option<i64>, week_reset: Option<i64>) -> Probed {
    Probed {
        reading: Reading::Measured { session, week },
        windows: Windows {
            session: Some(Win {
                used: session,
                resets_at: session_reset,
            }),
            week: Some(Win {
                used: week,
                resets_at: week_reset,
            }),
            week_models: Vec::new(),
            model_account: None,
            no_session_limit: false,
        },
        spend_limit: false,
        unknown: false,
        still_running: false,
        observed_at: None,
        carried: false,
        passive: false,
        text: false,
    }
}

const DAY: i64 = 86_400;

#[test]
fn logins_the_target_rule_would_not_pick_do_not_hold_overflow_closed() {
    let s = reporter();
    let wait = i64::try_from(s.overflow_wait).unwrap();
    let f = fleet(&["ceiling", "limited", "full", "credits"], &[]);
    f.mark_overflow("credits");
    f.limit("limited", "spend_limit", clock() + 3 * DAY);
    let t = clock();
    // Issue #3860: above the ceiling and without session room, so the
    // target rule would not pick it. With session room it is weekly room
    // and is taken before credits (`tests_issue_3860_cycle`).
    let ceiling = || probe(90.0, 98.0, Some(t + 600), Some(t + 5 * DAY));
    let limited = || probe(10.0, 10.0, None, None);
    let credits = || probe(0.0, 0.0, None, None);

    // A plan login resets inside the wait: nothing moves, and the log names it.
    let table = [
        ("ceiling", ceiling()),
        ("limited", limited()),
        (
            "full",
            probe(100.0, 40.0, Some(t + wait / 3), Some(t + 3 * DAY)),
        ),
        ("credits", credits()),
    ];
    let live = probe(100.0, 40.0, Some(t + wait / 3), Some(t + 3 * DAY));
    let out = run(&f, s, live, &table, &[]);
    let log = f.log();
    assert_ne!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("work"), "{log}");
    let held = alerts(&log);
    assert_eq!(held.len(), 1, "{log}");
    assert!(
        held[0].contains("full"),
        "the line names the holding login: {log}"
    );
    assert!(!held[0].contains("ceiling"), "{log}");
    assert!(!held[0].contains("limited"), "{log}");

    // Later, no plan login is a usable target and the next reset is past the
    // wait: the rotator moves onto the overflow profile.
    set_clock(t + wait + 60);
    f.limit("limited", "spend_limit", clock() + 3 * DAY);
    let t2 = clock();
    let far = Some(t2 + 3 * DAY);
    let table = [
        (
            "ceiling",
            probe(90.0, 98.0, Some(t2 + 600), Some(t2 + 5 * DAY)),
        ),
        ("limited", limited()),
        ("full", probe(100.0, 40.0, far, far)),
        ("credits", credits()),
    ];
    let out = run(&f, s, probe(100.0, 40.0, far, far), &table, &[]);
    let log = f.log();
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("credits"), "{log}");
}

/// The same fleet with the overflow profile live (`work`): the first cycle in
/// which a plan login is a target moves back onto it. The ceiling login has
/// come down to a week within the ceiling; the limited one meets its limit again.
#[test]
fn the_rotator_moves_back_in_the_first_cycle_a_plan_login_is_a_target() {
    let f = fleet(&["ceiling", "limited", "full"], &[]);
    f.mark_overflow("work");
    let t = clock();
    f.limit("limited", "spend_limit", clock() + 3 * DAY);
    let far = Some(t + 3 * DAY);
    let table = [
        ("ceiling", probe(0.0, 50.0, None, Some(t + 5 * DAY))),
        ("limited", probe(10.0, 10.0, None, None)),
        ("full", probe(100.0, 40.0, far, far)),
    ];
    let out = run(&f, reporter(), probe(0.0, 0.0, None, None), &table, &[]);
    let log = f.log();
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("ceiling"), "{log}");
}
