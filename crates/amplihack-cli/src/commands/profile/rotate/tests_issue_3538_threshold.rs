//! Issue #3538, the maintainer's field case of 1 December: after a session
//! reset the rotator moved between plan logins near their session limit
//! (from a live login at 100% onto one at 98%) and did not move onto the
//! usable credit login. A plan login whose session, fresh or stored with its
//! reset still ahead, is at or above `--session-at` is no room for a credit
//! tier (`overflow_near`).
//!
//! The real `run_cycle` runs on the `tests_issue_2910_fixture` fleet: a
//! private HOME and profile root in a temporary folder, `work` live at 100%
//! session, plan logins with the readings below, and `credit`, a credit
//! login marked in `overflow=` with a usable probe. No real login, rotator or
//! usage request is used.
//!
//! The tests assert on the decision, the outcome and the live login. They
//! pin no wording, no time and no retry count.
//!
//! Wired from `overflow_near.rs`.

use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::{Reading, ReadingSource, State, Window};
use crate::commands::profile::rotate::cycle::{Ctx, CycleOutcome, Mode};
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::{
    BOTH, Fleet, clock, fleet, lines_with, name, run_full, stub, unread,
};
use crate::commands::profile::rotate::decide::{self, Decision, Probed, Reason, Win, Windows};
use crate::commands::profile::rotate::log::msg;
use crate::commands::profile::rotate::measure::ProbeLabel;
use crate::commands::profile::rotate::observe::{Measurement, Snap};
use crate::commands::profile::rotate::settings::Settings;
use std::cell::RefCell;
use std::fs;
use std::os::unix::fs::PermissionsExt;

const HOUR: i64 = 3_600;
const DAY: i64 = 86_400;

thread_local! {
    static SEEN: RefCell<Option<Decision>> = const { RefCell::new(None) };
}

/// The fixture's stand-in, recording the decision.
fn recorded(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    let m = stub(ctx, snap)?;
    SEEN.with(|s| *s.borrow_mut() = Some(m.decision.clone()));
    Ok(m)
}

fn decision() -> Option<Decision> {
    SEEN.with(|s| s.borrow().clone())
}

/// A direct reading: the session resets in four hours, the week in three
/// days, both past `--overflow-wait`.
fn reading(session: f64, week: f64) -> Probed {
    let win = |used, reset| {
        Some(Win {
            used,
            resets_at: Some(reset),
        })
    };
    let full = session >= 100.0 || week >= 100.0;
    Probed {
        reading: if full {
            decide::Reading::Exhausted {
                session: Some(session),
                week: Some(week),
            }
        } else {
            decide::Reading::Measured { session, week }
        },
        windows: Windows {
            session: win(session, clock() + 4 * HOUR),
            week: win(week, clock() + 3 * DAY),
            week_models: Vec::new(),
            model_account: None,
            no_session_limit: false,
        },
        ..Probed::platform()
    }
}

/// The plan logins near their session limit, at `--session-at` or above,
/// with their weeks under the 95% ceiling. At 85/90 they read 94 to 100%,
/// as on 1 December; at 95/98, where 94% is still below the threshold, the
/// lowest reads 95%.
fn near(s: &Settings) -> [(&'static str, f64, f64); 4] {
    let lowest = 94f64.max(f64::from(s.session_at));
    [
        ("near-a", lowest, 60.0),
        ("near-b", 97.0, 70.0),
        ("near-c", 98.0, 50.0),
        ("near-d", 100.0, 40.0),
    ]
}

/// The plan logins with their weeks at 98 to 100%, above the ceiling.
/// Issue #3860: `spent-a` has no session room (94% is above `--session-at`
/// less `--margin` at both settings), so it is not weekly room; with a free
/// session it would come before the credit login (`tests_issue_3860_cycle`).
const SPENT: [(&str, f64, f64); 2] = [("spent-a", 94.0, 98.0), ("spent-b", 0.0, 100.0)];

/// The stored logins: the plan logins above and `credit`.
const FLEET: [&str; 7] = [
    "near-a", "near-b", "near-c", "near-d", "spent-a", "spent-b", "credit",
];

/// One cycle on the field fleet at `s`, with `extra` added to the probes
/// and `labels` for the probes that failed. `work` is live at 100%.
fn cycle(
    f: &Fleet,
    s: Settings,
    extra: &[(&'static str, Probed)],
    labels: &[(&str, ProbeLabel)],
) -> CycleOutcome {
    f.mark_overflow("credit");
    let live = reading(100.0, 60.0);
    let mut table: Vec<(&str, Probed)> = near(&s)
        .into_iter()
        .chain(SPENT)
        .map(|(who, session, week)| (who, reading(session, week)))
        .filter(|(who, _)| !extra.iter().any(|(x, _)| x == who))
        .collect();
    table.extend(extra.iter().cloned());
    table.push(("credit", reading(0.0, 41.0)));
    run_full(f, s, live, &table, labels, Mode::Watch, None, recorded)
}

fn assert_moved_to_credit(f: &Fleet, label: &str, out: CycleOutcome) {
    let log = f.log();
    let to_credit = Decision::Swap {
        to: name("credit"),
        reason: Reason::OverflowIn,
    };
    assert_eq!(decision(), Some(to_credit), "{label}: {log}");
    assert_eq!(out, CycleOutcome::Swapped, "{label}: {log}");
    assert!(f.live_is("credit"), "{label}: {log}");
    assert!(
        !f.live_is("near-c"),
        "{label}: no swap to the 98% login: {log}"
    );
}

#[test]
fn a_full_live_login_with_every_plan_login_near_or_spent_moves_to_the_credit_login() {
    for (label, s) in BOTH {
        let f = fleet(&FLEET, &[]);
        let out = cycle(&f, s(), &[], &[]);
        assert_moved_to_credit(&f, label, out);
        // The `per-token` and `overflow:` lines name the logins at or above
        // `--session-at` that the move passed over; the 100% logins and those
        // above the week ceiling are not eligible.
        let near = msg::no_plan_room(&[name("near-a"), name("near-b"), name("near-c")]);
        let log = f.log();
        assert_eq!(lines_with(&log, &near).len(), 2, "{label}: {log}");
    }
}

#[test]
fn the_same_fleet_with_one_plan_login_at_30_and_40_percent_swaps_to_it() {
    for (label, s) in BOTH {
        let f = fleet(&[&FLEET[..], &["fresh"]].concat(), &[]);
        let out = cycle(&f, s(), &[("fresh", reading(30.0, 40.0))], &[]);
        let log = f.log();
        assert!(
            matches!(decision(), Some(Decision::Swap { ref to, .. }) if to == &name("fresh")),
            "{label}: {:?}: {log}",
            decision()
        );
        assert_eq!(out, CycleOutcome::Swapped, "{label}: {log}");
        assert!(f.live_is("fresh"), "{label}: {log}");
    }
}

/// `near-c`'s reading in `usage.json`, ten minutes before the cycle: its
/// session at 98%, resetting at `session_reset`, and its week at 50%.
fn stored(f: &Fleet, session_reset: i64) {
    let dir = f.e.root.join(".auto-switch.d");
    fs::create_dir_all(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    let state = State::new(&f.e.root).unwrap();
    let mut file = state.try_load_usage().unwrap();
    file.accounts.insert(
        "near-c".to_string(),
        Reading {
            five_hour: Some(Window {
                used_percentage: 98.0,
                resets_at: session_reset,
            }),
            seven_day: Some(Window {
                used_percentage: 50.0,
                resets_at: clock() + 3 * DAY,
            }),
            week_models: Vec::new(),
            observed_at: clock() - 600,
            source: ReadingSource::Statusline,
        },
    );
    state.save_usage(&file).unwrap();
}

/// A login whose probe was rejected and whose stored session is at 98% with
/// its reset ahead is no room either, so it does not hold the credit move.
/// With the stored session's reset passed it is unknown and holds the credit
/// move, as before; the rotator then ranks the plan logins as it did before
/// issue #3538, so it is not on the credit login after the cycle.
#[test]
fn a_rejected_plan_login_stored_near_its_session_limit_does_not_hold_the_move() {
    for (label, s) in BOTH {
        let f = fleet(&FLEET, &[]);
        stored(&f, clock() + 2 * HOUR);
        let rejected = [("near-c", unread())];
        let out = cycle(&f, s(), &rejected, &[("near-c", ProbeLabel::Http429)]);
        assert_moved_to_credit(&f, label, out);

        let f = fleet(&FLEET, &[]);
        stored(&f, clock() - 60);
        cycle(&f, s(), &rejected, &[("near-c", ProbeLabel::Http429)]);
        let log = f.log();
        let credit = |d: &Decision| matches!(d, Decision::Swap { to, .. } if to == &name("credit"));
        assert!(!decision().is_some_and(|d| credit(&d)), "{label}: {log}");
        assert!(!f.live_is("credit"), "{label}: {log}");
    }
}
