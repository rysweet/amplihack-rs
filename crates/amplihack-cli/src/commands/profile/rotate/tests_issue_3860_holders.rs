//! Issue #3860, review round 6 item 6: the ALERT that names the plan logins
//! holding a usable credit login does not call a login above
//! `--target-week-max` a usable target now. Such a login is weekly room
//! (`near::above_room`), which the cycle may not take this cycle: off a live
//! login with room it is taken only when the wait gate would move onto
//! credits, and one in another organisation only once the live login is
//! spent. Its hold is [`Hold::AboveCeiling`], with its own text.
//!
//! Pure tests on readings and settings written here, at a fixed clock.
//! Wired from `overflow_capacity.rs`, so they reach the gate's private
//! helpers. No test reads the wording: the two texts are compared.

use super::holders;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::decide::Measured;
use crate::commands::profile::rotate::overflow::Hold;
use crate::commands::profile::rotate::overflow_msg::alert_overflow_held;
use crate::commands::profile::rotate::settings::Settings;
use crate::commands::profile::rotate::tests_issue_1870::rd;

const NOW: i64 = 1_796_000_000;

fn n(s: &str) -> ProfileName {
    ProfileName::parse(s).unwrap()
}

/// `--session-at 85 --week-at 90 --margin 3 --target-week-max 95`.
fn settings() -> Settings {
    Settings {
        session_at: 85,
        week_at: 90,
        margin: 3,
        upgrade_margin: 30,
        hold: 3600,
        interval: 60,
        overflow_wait: 1800,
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

fn login(name: &str, session: f64, week: f64) -> Measured {
    Measured::new(n(name), &rd(session, week, None))
}

#[test]
fn a_login_above_the_ceiling_holds_credits_as_weekly_room_not_as_a_target() {
    let s = settings();
    let above = [login("spare", 10.0, 97.0)];
    assert_eq!(
        holders(&s, (&above, &above), &[], NOW, false),
        vec![(n("spare"), Hold::AboveCeiling)]
    );
    let under = [login("spare", 10.0, 50.0)];
    assert_eq!(
        holders(&s, (&under, &under), &[], NOW, false),
        vec![(n("spare"), Hold::Target)],
        "a login under the ceiling is a usable target, as before"
    );
}

#[test]
fn the_alert_words_weekly_room_above_the_ceiling_apart_from_a_target() {
    let held = |h| alert_overflow_held("work", &[(n("spare"), h)]);
    assert_ne!(held(Hold::AboveCeiling), held(Hold::Target));
}
