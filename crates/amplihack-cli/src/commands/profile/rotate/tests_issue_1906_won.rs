//! Issue #1906: the due swap's line says why the target won. `won` and
//! `ahead` in `walk_due.rs` name the step of the ranking (`target::order`)
//! that put the target first. These tests pin each step with readings that
//! differ in that step only, and check over a grid of readings that `ahead`
//! names the name step exactly when `order` is decided by name alone, so a
//! new step in `order` that `ahead` does not know shows here. They assert on
//! the `Won` value, never on its words.

use super::{ahead, won};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::decide::target::{order, ranked};
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::reporter_deployed;
use crate::commands::profile::rotate::decide::{Measured, Probed, Reading, Win, Windows};
use crate::commands::profile::rotate::log::wake_msg::Won;
use crate::commands::profile::usage_parse::UsageWindow;
use std::cmp::Ordering;

fn n(s: &str) -> ProfileName {
    ProfileName::parse(s).unwrap()
}

/// A login read at `session` and `week`, with a model week at `model` when
/// it is given.
fn login(name: &str, session: f64, week: f64, model: Option<f64>) -> Measured {
    let win = |used: f64| {
        Some(Win {
            used,
            resets_at: None,
        })
    };
    let week_models = model
        .map(|used| UsageWindow {
            observed_at: None,
            label: "opus".into(),
            used_percentage: used,
            resets_text: None,
            resets_at: None,
        })
        .into_iter()
        .collect();
    let p = Probed {
        reading: Reading::Measured { session, week },
        windows: Windows {
            session: win(session),
            week: win(week),
            week_models,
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
    };
    Measured::new(n(name), &p)
}

/// Why `to` won among `kept`, ranked with no floor, at the flags of the
/// issue's comment: `--session-at 95 --week-at 98 --margin 3`.
fn why(kept: &[Measured], to: &str) -> Won {
    let s = reporter_deployed();
    let ranked = ranked(&s, kept, 0, 0);
    won(&s, kept, &ranked, &n(to), 0)
}

#[test]
fn the_only_login_with_room_won_as_the_only_one() {
    assert_eq!(why(&[login("aspen", 10.0, 20.0, None)], "aspen"), Won::Only);
}

#[test]
fn a_target_first_by_room_in_every_model_week_won_by_model_room() {
    let kept = [
        login("aspen", 10.0, 10.0, Some(99.0)),
        login("birch", 30.0, 10.0, None),
    ];
    assert_eq!(why(&kept, "birch"), Won::ModelRoom);
}

#[test]
fn a_target_first_by_a_session_below_the_line_won_by_session_below() {
    let kept = [
        login("aspen", 96.0, 10.0, None),
        login("birch", 30.0, 10.0, None),
    ];
    assert_eq!(why(&kept, "birch"), Won::SessionBelow);
}

#[test]
fn a_nearer_all_models_renewal_wins_even_when_a_model_renews_later() {
    let mut a = login("aspen", 10., 60., Some(70.));
    let mut b = login("birch", 10., 10., Some(20.));
    a.windows.week.as_mut().unwrap().resets_at = Some(3600);
    b.windows.week.as_mut().unwrap().resets_at = Some(7200);
    a.windows.week_models[0].resets_at = Some(7200);
    b.windows.week_models[0].resets_at = Some(3600);
    assert_eq!(why(&[a, b], "aspen"), Won::Renewal);
}

#[test]
fn a_target_first_by_more_room_won_by_room() {
    let kept = [
        login("aspen", 40.0, 20.0, None),
        login("birch", 10.0, 20.0, None),
    ];
    assert_eq!(why(&kept, "birch"), Won::Room);
}

#[test]
fn a_target_first_by_the_lower_week_at_equal_room_won_by_week() {
    let kept = [
        login("aspen", 30.0, 20.0, None),
        login("birch", 30.0, 10.0, None),
    ];
    assert_eq!(why(&kept, "birch"), Won::Week);
}

#[test]
fn a_target_first_by_name_at_equal_room_and_week_won_by_name() {
    let kept = [
        login("birch", 30.0, 10.0, None),
        login("aspen", 30.0, 10.0, None),
    ];
    assert_eq!(why(&kept, "aspen"), Won::Name);
}

/// Issue #3157: `aspen` comes first by name, but another rotator records
/// it as live, so `birch` won by that record and not by name.
#[test]
fn a_target_first_because_the_other_is_live_elsewhere_won_by_that_record() {
    let elsewhere = [n("aspen")].into_iter().collect();
    let kept = [
        login("aspen", 30.0, 10.0, None).elsewhere(&elsewhere),
        login("birch", 30.0, 10.0, None),
    ];
    assert_eq!(why(&kept, "birch"), Won::NotLiveElsewhere);
}

#[test]
fn a_target_the_ranking_did_not_put_first_won_by_another_rule() {
    let kept = [
        login("aspen", 10.0, 10.0, None),
        login("birch", 30.0, 10.0, None),
    ];
    assert_eq!(why(&kept, "birch"), Won::Other);
    assert_eq!(why(&kept, "cedar"), Won::Other);
    assert_eq!(why(&[], "aspen"), Won::Other);
}

/// Over a grid of readings, `ahead` names the name step exactly when two
/// logins with the same name would rank equal, so it never gives a reason
/// for a step `order` did not use, and never misses one it did.
#[test]
fn ahead_names_the_name_step_exactly_when_order_is_decided_by_name() {
    let s = reporter_deployed();
    let mut grid = Vec::new();
    for session in [10.0, 30.0, 94.0, 96.0] {
        for week in [10.0, 30.0, 60.0] {
            for model in [None, Some(50.0), Some(99.0)] {
                grid.push((session, week, model));
            }
        }
    }
    for &(sa, wa, ma) in &grid {
        for &(sb, wb, mb) in &grid {
            let (a, b) = (login("aspen", sa, wa, ma), login("birch", sb, wb, mb));
            let (Ok(ra), Ok(rb)) = (fit(&a), fit(&b)) else {
                continue;
            };
            if order(&s, (&a, ra), (&b, rb), 0) != Ordering::Less {
                continue;
            }
            let same = login("aspen", sb, wb, mb);
            let by_name = order(&s, (&a, ra), (&same, rb), 0) == Ordering::Equal;
            let step = ahead(&s, (&a, ra), (&b, rb), 0);
            assert_eq!(
                step == Won::Name,
                by_name,
                "a {sa}/{wa}/{ma:?} over b {sb}/{wb}/{mb:?} gave {step:?}"
            );
        }
    }
}

fn fit(m: &Measured) -> Result<u8, ()> {
    crate::commands::profile::rotate::decide::target::fit(m, reporter_deployed().target_week_max)
        .map_err(|_| ())
}

/// Issue #3157, ruling 12: `aspen` has more room, but another rotator
/// records it as live, so `birch`, with less room, won by that record and
/// not by room.
#[test]
fn a_target_with_less_room_first_because_the_other_is_live_elsewhere_won_by_that_record() {
    let elsewhere = [n("aspen")].into_iter().collect();
    let kept = [
        login("aspen", 10.0, 10.0, None).elsewhere(&elsewhere),
        login("birch", 30.0, 10.0, None),
    ];
    assert_eq!(why(&kept, "birch"), Won::NotLiveElsewhere);
}

#[test]
fn a_session_that_lasts_wins_before_renewal() {
    let s = reporter_deployed();
    let mut soon = login("aspen", 83., 20., None);
    soon.windows.week.as_mut().unwrap().resets_at = Some(3600);
    let later = login("birch", 0., 20., None);
    let kept = [soon.with_rise(&s, 12.), later.with_rise(&s, 12.)];
    assert_eq!(why(&kept, "birch"), Won::SessionLasts);
}
