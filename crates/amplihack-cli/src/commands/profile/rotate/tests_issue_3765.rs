//! Issue #3765, the overflow gate alone: a plan login holds the move onto
//! overflow as a usable target only with the session room a swap target
//! needs (rule 1 of #1906, `session_room::has_session_room`). Under
//! `--session-at 95 --margin 3` a login at 93% is no room and holds no
//! credit tier; one at 92% is room. The API-key hold of an eligible login is
//! unchanged.
//!
//! Pure tests on readings and settings written here, at a fixed clock.
//! Wired from `overflow_capacity.rs`, so they reach the gate's private
//! helpers.

use super::super::near::{plan_room, rooms};
use super::holders;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::decide::{
    Measured, Probed, Reading, Win, Windows, session_room,
};
use crate::commands::profile::rotate::overflow::Hold;
use crate::commands::profile::rotate::settings::Settings;

const NOW: i64 = 1_796_000_000;
/// Beyond `--overflow-wait`, so no login regains within it.
const RESET: i64 = NOW + 4 * 3_600;

fn n(s: &str) -> ProfileName {
    ProfileName::parse(s).unwrap()
}

/// `--session-at 95 --margin 3 --week-at 90 --target-week-max 95
/// --overflow-wait 300`.
fn settings() -> Settings {
    Settings {
        session_at: 95,
        week_at: 90,
        margin: 3,
        upgrade_margin: 30,
        hold: 3600,
        interval: 60,
        overflow_wait: 300,
        overflow_unknown_reset: false,
        target_week_max: 95,
        overflow_ignores_model_week: Default::default(),
        sign_in_end_margin: 7200,
        sign_in_end_alert_days: 3,
        models: Default::default(),
        credit_fallback: Default::default(),
        shared_live: Default::default(),
        approve_account_moves: true,
    }
}

/// The login `name` at `session` percent of its session and 10% of its
/// week, both resetting at [`RESET`].
fn login(name: &str, session: f64) -> Measured {
    let win = |used| {
        Some(Win {
            used,
            resets_at: Some(RESET),
        })
    };
    let reading = if session >= 100.0 {
        Reading::Exhausted {
            session: Some(session),
            week: Some(10.0),
        }
    } else {
        Reading::Measured {
            session,
            week: 10.0,
        }
    };
    let p = Probed {
        reading,
        windows: Windows {
            session: win(session),
            week: win(10.0),
            week_models: Vec::new(),
            model_account: None,
            no_session_limit: false,
        },
        ..Probed::platform()
    };
    Measured::new(n(name), &p)
}

#[test]
fn the_overflow_gate_and_the_target_rule_agree_at_the_margin() {
    let s = settings();
    for (session, room) in [(92.0, true), (93.0, false), (94.0, false), (95.0, false)] {
        let c = login("spare", session);
        assert_eq!(plan_room(&s, &c), room, "{session}%");
        assert_eq!(
            session_room::has_session_room(&s, &c),
            room,
            "the target rule at {session}%"
        );
    }
}

#[test]
fn a_plan_login_short_of_the_margin_holds_no_credit_tier() {
    let s = settings();
    let live = login("work", 100.0);
    let r = rooms(&s, &live, &[login("spare", 93.0)]);
    assert!(!r.below_at, "93% is no room");
    assert!(r.near, "it still holds the API key");
    let r = rooms(&s, &live, &[login("spare", 92.0)]);
    assert!(r.below_at, "92% is room");
}

#[test]
fn the_live_login_keeps_its_below_session_at_test() {
    let s = settings();
    let r = rooms(&s, &login("work", 94.0), &[]);
    assert!(
        r.below_at,
        "a live login below --session-at stays off overflow"
    );
}

#[test]
fn holders_name_a_login_short_of_the_margin_only_for_the_api_key() {
    let s = settings();
    let plan = [login("spare", 93.0)];
    assert!(
        holders(&s, (&plan, &plan), &[], NOW, false).is_empty(),
        "no hold on a credit tier"
    );
    assert_eq!(
        holders(&s, (&plan, &plan), &[], NOW, true),
        vec![(n("spare"), Hold::Target)],
        "the API-key hold is unchanged"
    );
    let plan = [login("spare", 92.0)];
    assert_eq!(
        holders(&s, (&plan, &plan), &[], NOW, false),
        vec![(n("spare"), Hold::Target)],
        "92% holds the credit tier"
    );
}
