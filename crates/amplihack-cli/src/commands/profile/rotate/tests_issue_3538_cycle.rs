//! Issue #3538: a plan login whose probe was rejected (HTTP 429) is not
//! unknown when its stored reading shows a window at 100% whose stated reset
//! is still ahead, so it no longer holds the move onto a credit login.
//!
//! The real `run_cycle` runs on the `tests_issue_2910_fixture` fleet: a
//! private HOME and profile root in a temporary folder, `work` live with no
//! room (its session full, resetting in three days), `credit` a credit login
//! marked in `overflow=` with a usable probe, and `held` a plan login whose
//! probe came back rejected. `held`'s stored reading is written to the
//! profile root's own `usage.json`. The fixture's stand-in usage source runs
//! the real decision on the fixture's synthetic clock; no real login,
//! rotator or usage request is used.
//!
//! The tests assert on the outcome, the live login and the decision's own
//! record of the unknown, holding and counted-full logins. They pin no
//! wording, no time and no retry count.
//!
//! Wired from `stored_full.rs`.

use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::{Reading, ReadingSource, State, Window};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::cycle::{Ctx, CycleOutcome, Mode};
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::{
    BOTH, Fleet, clock, fleet, lines_with, name, run_full, stub, unread,
};
use crate::commands::profile::rotate::decide::{Decision, Probed, Reason, Win, Windows};
use crate::commands::profile::rotate::log::msg;
use crate::commands::profile::rotate::measure::ProbeLabel;
use crate::commands::profile::rotate::observe::{Measurement, Snap};
use crate::commands::profile::rotate::overflow::Hold;
use std::cell::RefCell;
use std::fs;
use std::os::unix::fs::PermissionsExt;

const HOUR: i64 = 3_600;
const DAY: i64 = 86_400;

/// What the cycle's decision recorded.
#[derive(Clone, Default)]
struct Seen {
    decision: Option<Decision>,
    unknown_plan: Vec<ProfileName>,
    key_held: Vec<ProfileName>,
    overflow_held: Vec<(ProfileName, Hold)>,
    full: Vec<ProfileName>,
}

thread_local! {
    static SEEN: RefCell<Seen> = RefCell::new(Seen::default());
}

/// The fixture's stand-in, recording what the decision returned.
fn recorded(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    let m = stub(ctx, snap)?;
    SEEN.with(|s| {
        *s.borrow_mut() = Seen {
            decision: Some(m.decision.clone()),
            unknown_plan: m.unknown_plan.clone(),
            key_held: m.key_held.clone(),
            overflow_held: m.overflow_held.clone(),
            full: m.seen.extra.full.keys().cloned().collect(),
        };
    });
    Ok(m)
}

/// A direct reading of both windows, each `(percent used, reset)`.
fn reading(session: (f64, i64), week: (f64, i64)) -> Probed {
    let win = |(used, reset): (f64, i64)| {
        Some(Win {
            used,
            resets_at: Some(reset),
        })
    };
    let full = session.0 >= 100.0 || week.0 >= 100.0;
    Probed {
        reading: if full {
            crate::commands::profile::rotate::decide::Reading::Exhausted {
                session: Some(session.0),
                week: Some(week.0),
            }
        } else {
            crate::commands::profile::rotate::decide::Reading::Measured {
                session: session.0,
                week: week.0,
            }
        },
        windows: Windows {
            session: win(session),
            week: win(week),
            week_models: Vec::new(),
            model_account: None,
            no_session_limit: false,
        },
        ..Probed::platform()
    }
}

/// `held`'s reading in `usage.json`, taken ten minutes before the cycle:
/// its session at 20% and its week at `week` percent, resetting at
/// `week_reset`.
fn stored(f: &Fleet, week: f64, week_reset: i64) {
    let dir = f.e.root.join(".auto-switch.d");
    fs::create_dir_all(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    let state = State::new(&f.e.root).unwrap();
    let mut file = state.try_load_usage().unwrap();
    let at = clock() - 600;
    file.accounts.insert(
        "held".to_string(),
        Reading {
            five_hour: Some(Window {
                used_percentage: 20.0,
                resets_at: clock() + 2 * HOUR,
            }),
            seven_day: Some(Window {
                used_percentage: week,
                resets_at: week_reset,
            }),
            week_models: Vec::new(),
            observed_at: at,
            source: ReadingSource::Statusline,
        },
    );
    state.save_usage(&file).unwrap();
}

/// One cycle: `work` live with no room, `credit` usable, `held` rejected.
fn cycle(f: &Fleet, s: crate::commands::profile::rotate::settings::Settings) -> CycleOutcome {
    f.mark_overflow("credit");
    let far = clock() + 3 * DAY;
    let live = reading((100.0, far), (44.0, far));
    let credit = reading((0.0, clock() + 4 * HOUR), (41.0, far));
    let table = [("held", unread()), ("credit", credit)];
    let labels = [("held", ProbeLabel::Http429)];
    run_full(f, s, live, &table, &labels, Mode::Watch, None, recorded)
}

fn seen() -> Seen {
    SEEN.with(|s| s.borrow().clone())
}

#[test]
fn a_rejected_plan_login_whose_stored_week_is_full_does_not_hold_the_move() {
    for (label, s) in BOTH {
        let f = fleet(&["held", "credit"], &[]);
        stored(&f, 100.0, clock() + 3 * DAY);
        let out = cycle(&f, s());
        let log = f.log();
        let seen = seen();
        let to_credit = Decision::Swap {
            to: name("credit"),
            reason: Reason::OverflowIn,
        };
        assert_eq!(seen.decision, Some(to_credit), "{label}: {log}");
        assert_eq!(out, CycleOutcome::Swapped, "{label}: {log}");
        assert!(f.live_is("credit"), "{label}: {log}");
        let held = name("held");
        assert_eq!(seen.full, vec![held.clone()], "{label}: counted full");
        assert!(!seen.unknown_plan.contains(&held), "{label}");
        assert!(!seen.key_held.contains(&held), "{label}");
        assert!(
            seen.overflow_held.iter().all(|(n, _)| n != &held),
            "{label}"
        );
        let note = msg::counted_full([&held]);
        assert_eq!(
            lines_with(&log, &note).len(),
            1,
            "{label}: the per-token line: {log}"
        );
    }
}

/// The move stays held, as before, and `held` is still unknown.
fn assert_held(f: &Fleet, label: &str, out: CycleOutcome) {
    let log = f.log();
    let seen = seen();
    let held = name("held");
    assert_ne!(out, CycleOutcome::Swapped, "{label}: {log}");
    assert!(!f.live_is("credit"), "{label}: {log}");
    assert!(seen.unknown_plan.contains(&held), "{label}: {log}");
    assert!(seen.full.is_empty(), "{label}: {log}");
}

#[test]
fn a_rejected_plan_login_whose_stored_reading_has_room_still_holds_the_move() {
    for (label, s) in BOTH {
        let f = fleet(&["held", "credit"], &[]);
        stored(&f, 60.0, clock() + 3 * DAY);
        let out = cycle(&f, s());
        assert_held(&f, label, out);
    }
}

#[test]
fn a_rejected_plan_login_with_no_stored_reading_still_holds_the_move() {
    for (label, s) in BOTH {
        let f = fleet(&["held", "credit"], &[]);
        let out = cycle(&f, s());
        assert_held(&f, label, out);
    }
}

#[test]
fn a_rejected_plan_login_whose_full_week_has_reset_still_holds_the_move() {
    for (label, s) in BOTH {
        let f = fleet(&["held", "credit"], &[]);
        stored(&f, 100.0, clock() - 60);
        let out = cycle(&f, s());
        assert_held(&f, label, out);
    }
}
