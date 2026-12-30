//! `rotate::decide`: the pure decision rule (D1-D5, issue #1592).
//!
//! Contract:
//! - `Reading::{Measured { session: f64, week: f64 }, Exhausted { session:
//!   Option<f64>, week: Option<f64> }, Failed}`, built from a probe with
//!   `Reading::from_report(&UsageReport)`. An exhausted reading keeps the
//!   windows read (#1846): the window that ran out is `Some(>= 100)`, the
//!   other is stored as read, or `None` when the report has no such window.
//! - `Reading::headroom() -> Option<u8>`: `None` for a failed probe,
//!   `Some(0)` when exhausted, else `100 - max(session, week)` rounded down
//!   and clamped to 0..=100.
//! - `Measured { name: ProfileName, reading: Reading }`.
//! - `decide(&Settings, live: &Reading, candidates: &[Measured], swapped_at:
//!   Option<i64>, now: i64) -> Decision`, where `Decision` is `Stay`,
//!   `Swap { to, reason: Reason::{Threshold, Upgrade} }` or `Alert`.

use super::decide::{Decision, Measured, Reading, Reason, Windows, decide};
use super::settings::Settings;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::usage_parse::{UsageReport, UsageState, UsageWindow};

const NOW: i64 = 1_760_000_000;

fn settings() -> Settings {
    Settings {
        session_at: 85,
        week_at: 90,
        margin: 5,
        upgrade_margin: 30,
        hold: 3600,
        interval: 600,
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

fn r(session: f64, week: f64) -> Reading {
    Reading::Measured { session, week }
}

fn exhausted(session: Option<f64>, week: Option<f64>) -> Reading {
    Reading::Exhausted { session, week }
}

fn c(name: &str, reading: Reading) -> Measured {
    Measured {
        name: ProfileName::parse(name).unwrap(),
        reading,
        windows: Windows::default(),
        spend_limit: false,
        unknown: false,
        live_elsewhere: false,
        model_unread: false,
        confirmed_first: false,
        short_session: false,
    }
}

fn swap(to: &str, reason: Reason) -> Decision {
    Decision::Swap {
        to: ProfileName::parse(to).unwrap(),
        reason,
    }
}

fn window(label: &str, used: f64) -> UsageWindow {
    UsageWindow {
        observed_at: None,
        label: label.into(),
        used_percentage: used,
        resets_text: None,
        resets_at: None,
    }
}

fn report(state: UsageState, session: Option<f64>, week: Option<f64>) -> UsageReport {
    UsageReport {
        state,
        session: session.map(|u| window("session", u)),
        week_all: week.map(|u| window("all models", u)),
        week_models: Vec::new(),
        session_limit: true,
        observed_at: None,
    }
}

// --- Readings and headroom -------------------------------------------------

#[test]
fn headroom_is_the_worse_window_rounded_down() {
    assert_eq!(r(20.0, 30.0).headroom(), Some(70));
    assert_eq!(r(85.5, 10.0).headroom(), Some(14));
    assert_eq!(r(0.0, 0.0).headroom(), Some(100));
    assert_eq!(r(120.0, 0.0).headroom(), Some(0), "clamped");
    assert_eq!(Reading::EXHAUSTED.headroom(), Some(0));
    assert_eq!(Reading::Failed.headroom(), None);
}

#[test]
fn readings_from_probe_reports() {
    let ok = Reading::from_report(&report(UsageState::Ok, Some(20.0), Some(30.0)));
    assert_eq!(ok, r(20.0, 30.0));
    let no_session = Reading::from_report(&report(UsageState::Ok, None, Some(30.0)));
    assert_eq!(no_session, r(0.0, 30.0), "a missing session window is 0%");
    let no_week = Reading::from_report(&report(UsageState::Ok, Some(20.0), None));
    assert_eq!(no_week, Reading::Failed, "a missing week window fails");
    assert_eq!(
        Reading::from_report(&report(
            UsageState::SessionExhausted,
            Some(100.0),
            Some(50.0)
        )),
        exhausted(Some(100.0), Some(50.0))
    );
    assert_eq!(
        Reading::from_report(&report(
            UsageState::WeeklyExhausted,
            Some(100.0),
            Some(50.0)
        )),
        exhausted(Some(100.0), Some(100.0)),
        "the exhausted week is never shown below 100%"
    );
    for s in [
        UsageState::SpendLimit,
        UsageState::NotLoggedIn,
        UsageState::Timeout,
        UsageState::Unparsed,
        UsageState::Error,
    ] {
        assert_eq!(
            Reading::from_report(&report(s, Some(1.0), Some(1.0))),
            Reading::Failed,
            "{s:?}"
        );
    }
}

// --- Threshold swaps -------------------------------------------------------

#[test]
fn session_threshold_is_inclusive() {
    let cands = [c("spare", r(0.0, 0.0))];
    assert_eq!(
        decide(&settings(), &r(84.0, 0.0), &cands, None, NOW),
        swap("spare", Reason::Upgrade),
        "below the threshold only an upgrade can happen"
    );
    assert_eq!(
        decide(&settings(), &r(85.0, 0.0), &cands, None, NOW),
        swap("spare", Reason::Threshold)
    );
}

#[test]
fn week_threshold_is_inclusive() {
    let cands = [c("spare", r(0.0, 70.0))];
    assert_eq!(
        decide(&settings(), &r(0.0, 89.0), &cands, None, NOW),
        Decision::Stay,
        "headroom 11 vs 30: below the upgrade margin"
    );
    assert_eq!(
        decide(&settings(), &r(0.0, 90.0), &cands, None, NOW),
        swap("spare", Reason::Threshold)
    );
}

#[test]
fn margin_of_five_is_inclusive_and_four_is_not_enough() {
    // live headroom 10.
    let live = r(90.0, 0.0);
    let five = [c("spare", r(85.0, 0.0))];
    assert_eq!(
        decide(&settings(), &live, &five, None, NOW),
        swap("spare", Reason::Threshold)
    );
    let four = [c("spare", r(86.0, 0.0))];
    assert_eq!(
        decide(&settings(), &live, &four, None, NOW),
        Decision::Alert
    );
}

#[test]
fn a_failed_live_probe_needs_a_swap_with_live_headroom_zero() {
    assert_eq!(
        decide(
            &settings(),
            &Reading::Failed,
            &[c("spare", r(95.0, 0.0))],
            None,
            NOW
        ),
        swap("spare", Reason::Threshold),
        "headroom 5 meets the margin against 0"
    );
    assert_eq!(
        decide(
            &settings(),
            &Reading::Failed,
            &[c("spare", r(96.0, 0.0))],
            None,
            NOW
        ),
        Decision::Alert
    );
}

#[test]
fn an_exhausted_live_login_needs_a_swap() {
    assert_eq!(
        decide(
            &settings(),
            &Reading::EXHAUSTED,
            &[c("spare", r(50.0, 50.0))],
            None,
            NOW
        ),
        swap("spare", Reason::Threshold)
    );
}

#[test]
fn no_candidates_at_a_threshold_is_an_alert() {
    assert_eq!(
        decide(&settings(), &r(99.0, 0.0), &[], None, NOW),
        Decision::Alert
    );
}

#[test]
fn failed_and_exhausted_candidates_are_never_chosen() {
    let cands = [
        c("a-failed", Reading::Failed),
        c("b-exhausted", Reading::EXHAUSTED),
    ];
    assert_eq!(
        decide(&settings(), &r(90.0, 0.0), &cands, None, NOW),
        Decision::Alert
    );
}

#[test]
fn the_best_candidate_wins_and_ties_go_to_the_first_name() {
    let cands = [
        c("zed", r(10.0, 0.0)),
        c("mid", r(40.0, 0.0)),
        c("alpha", r(10.0, 0.0)),
    ];
    assert_eq!(
        decide(&settings(), &r(90.0, 0.0), &cands, None, NOW),
        swap("alpha", Reason::Threshold),
        "alpha and zed both have room 90 and week 0; alpha sorts first"
    );
    // Issue #2910 (F3): with equal room the lower week comes before the name.
    let cands = [c("alpha", r(10.0, 10.0)), c("zed", r(10.0, 0.0))];
    assert_eq!(
        decide(&settings(), &r(90.0, 0.0), &cands, None, NOW),
        swap("zed", Reason::Threshold),
        "both have room 90; zed's week is lower"
    );
}

#[test]
fn threshold_swaps_are_never_held() {
    let cands = [c("spare", r(0.0, 0.0))];
    assert_eq!(
        decide(&settings(), &r(90.0, 0.0), &cands, Some(NOW - 1), NOW),
        swap("spare", Reason::Threshold)
    );
}

// --- Upgrades and the hold -------------------------------------------------

#[test]
fn upgrade_margin_of_thirty_is_inclusive_and_twenty_five_is_not_enough() {
    // live headroom 50.
    let live = r(50.0, 0.0);
    assert_eq!(
        decide(&settings(), &live, &[c("spare", r(20.0, 0.0))], None, NOW),
        swap("spare", Reason::Upgrade)
    );
    assert_eq!(
        decide(&settings(), &live, &[c("spare", r(25.0, 0.0))], None, NOW),
        Decision::Stay
    );
}

#[test]
fn an_upgrade_margin_of_zero_never_swaps_to_equal_headroom() {
    // With `--hold 0`, an equal-headroom upgrade would swap back every cycle.
    let s = Settings {
        upgrade_margin: 0,
        hold: 0,
        ..settings()
    };
    let live = r(50.0, 0.0);
    assert_eq!(
        decide(&s, &live, &[c("spare", r(50.0, 0.0))], None, NOW),
        Decision::Stay
    );
    assert_eq!(
        decide(&s, &live, &[c("spare", r(49.0, 0.0))], None, NOW),
        swap("spare", Reason::Upgrade)
    );
}

#[test]
fn no_upgrade_during_the_hold() {
    let cands = [c("spare", r(0.0, 0.0))];
    let live = r(50.0, 0.0);
    assert_eq!(
        decide(&settings(), &live, &cands, Some(NOW - 3599), NOW),
        Decision::Stay
    );
    assert_eq!(
        decide(&settings(), &live, &cands, Some(NOW - 3600), NOW),
        swap("spare", Reason::Upgrade),
        "the hold has ended at exactly `hold` seconds"
    );
}

#[test]
fn hold_zero_disables_the_hold() {
    let s = Settings {
        hold: 0,
        ..settings()
    };
    assert_eq!(
        decide(
            &s,
            &r(50.0, 0.0),
            &[c("spare", r(0.0, 0.0))],
            Some(NOW),
            NOW
        ),
        swap("spare", Reason::Upgrade)
    );
}

#[test]
fn a_swap_time_in_the_future_still_holds() {
    let cands = [c("spare", r(0.0, 0.0))];
    assert_eq!(
        decide(&settings(), &r(50.0, 0.0), &cands, Some(NOW + 10), NOW),
        Decision::Stay
    );
}

#[test]
fn custom_thresholds_and_margins_apply() {
    let s = Settings {
        session_at: 50,
        margin: 0,
        ..settings()
    };
    // Issue #2910 changed this expectation (ruling D1): a move from a live
    // login with room needs `max(--margin, 1)` more room, so with margin 0
    // equal room is not enough and one more point is.
    assert_eq!(
        decide(&s, &r(50.0, 0.0), &[c("spare", r(50.0, 0.0))], None, NOW),
        Decision::Alert,
        "margin 0: equal room is not enough"
    );
    assert_eq!(
        decide(&s, &r(50.0, 0.0), &[c("spare", r(49.0, 0.0))], None, NOW),
        swap("spare", Reason::Threshold),
        "margin 0: one more point is"
    );
}

#[test]
fn a_dry_run_reports_the_outcome_it_previewed() {
    use super::cycle::CycleOutcome;
    use super::dry_run::would;
    assert_eq!(would(&Decision::Stay), CycleOutcome::Stayed);
    assert_eq!(
        would(&swap("spare", Reason::Threshold)),
        CycleOutcome::Swapped
    );
    assert_eq!(would(&Decision::Alert), CycleOutcome::Alerted);
}

// --- Issue #1818: plans with no session limit -------------------------------

/// The rotator's reading of a `/usage` text, through the real parser.
fn read(text: &str) -> Reading {
    let rep = crate::commands::profile::usage_parse::parse_usage(text, "", NOW);
    Reading::from_report(&rep)
}

const RESET: &str = "· resets 3am (UTC)";

fn exhausted_session(week: u32) -> String {
    format!("Current session: 100% used {RESET}\nCurrent week (all models): {week}% used {RESET}\n")
}

fn weekly_only(week: u32) -> String {
    format!("Current week (all models): {week}% used {RESET}\n")
}

fn no_reset_session(session: u32, week: u32) -> String {
    format!("Current session: {session}% used\nCurrent week (all models): {week}% used {RESET}\n")
}

#[test]
fn a_profile_with_no_session_limit_reads_on_its_week_alone() {
    assert_eq!(read(&weekly_only(30)), r(0.0, 30.0));
    assert_eq!(read(&no_reset_session(0, 30)), r(0.0, 30.0));
    assert_eq!(read(&no_reset_session(0, 89)), r(0.0, 89.0));
    assert_eq!(read(&weekly_only(100)), exhausted(None, Some(100.0)));
    assert_eq!(
        read(&exhausted_session(30)),
        exhausted(Some(100.0), Some(30.0))
    );
}

/// Crusty round 1 on #1829: a session above 0% with no reset clause is a
/// session window, so the rotator reads it and never picks it when full.
#[test]
fn a_session_above_0_with_no_reset_is_read_as_a_session() {
    assert_eq!(read(&no_reset_session(47, 30)), r(47.0, 30.0));
    assert_eq!(
        read(&no_reset_session(100, 30)),
        exhausted(Some(100.0), Some(30.0))
    );
    let cands = [
        c("a-spent", read(&no_reset_session(100, 10))),
        c("b-free", read(&weekly_only(30))),
    ];
    assert_eq!(
        decide(
            &settings(),
            &read(&exhausted_session(20)),
            &cands,
            None,
            NOW
        ),
        swap("b-free", Reason::Threshold),
    );
}

#[test]
fn the_rotator_picks_the_no_session_limit_profile_when_the_rest_are_session_exhausted() {
    for text in [weekly_only(30), no_reset_session(0, 30)] {
        let cands = [
            c("a-spent", read(&exhausted_session(10))),
            c("b-free", read(&text)),
            c("c-spent", read(&exhausted_session(5))),
        ];
        assert_eq!(
            decide(
                &settings(),
                &read(&exhausted_session(20)),
                &cands,
                None,
                NOW
            ),
            swap("b-free", Reason::Threshold),
            "{text}"
        );
    }
}

#[test]
fn a_live_profile_with_no_session_limit_stays_below_the_week_threshold() {
    let cands = [c("spare", read(&exhausted_session(0)))];
    for text in [weekly_only(89), no_reset_session(0, 89)] {
        assert_eq!(
            decide(&settings(), &read(&text), &cands, None, NOW),
            Decision::Stay,
            "{text}"
        );
    }
}

#[test]
fn a_live_profile_with_no_session_limit_swaps_at_the_week_threshold() {
    let cands = [c("spare", r(10.0, 10.0))];
    for text in [weekly_only(90), no_reset_session(0, 90), weekly_only(100)] {
        assert_eq!(
            decide(&settings(), &read(&text), &cands, None, NOW),
            swap("spare", Reason::Threshold),
            "{text}"
        );
    }
}

/// Crusty round 2 on #1829, ported to the one target rule (issue #2910): a
/// weekly-only login reads as `Measured { session: 0, week }`, so it is in
/// the first tier and wins over a login past `--session-at` with a lower
/// week; exhausted logins are never chosen. Live on a no-session-limit login
/// at week 95 (room 5), nothing has the 10 it needs (D1): the ALERT, which
/// `no_move` turns into a stay note.
#[test]
fn plan_room_picks_the_no_session_limit_login_in_the_first_tier() {
    let s = settings();
    let live = read(&exhausted_session(20));
    let past =
        format!("Current session: 92% used {RESET}\nCurrent week (all models): 10% used {RESET}\n");
    for text in [weekly_only(40), no_reset_session(0, 40)] {
        assert_eq!(read(&text), r(0.0, 40.0), "{text}");
        let plan = [
            c("a-spent", read(&exhausted_session(10))),
            c("b-free", read(&text)),
            c("c-past", read(&past)),
        ];
        assert_eq!(
            decide(&s, &live, &plan, None, NOW),
            swap("b-free", Reason::Threshold),
            "the first tier holds only the no-session-limit login: {text}"
        );
    }
    let live = read(&weekly_only(95));
    let plan = [
        c("a-spent", read(&exhausted_session(10))),
        c("c-past", read(&past)),
    ];
    assert_eq!(decide(&s, &live, &plan, None, NOW), Decision::Alert);
}

// --- Issue #1846: an exhausted reading keeps the measured figures -----------

fn from(state: UsageState, session: Option<f64>, week: Option<f64>) -> Reading {
    Reading::from_report(&report(state, session, week))
}

#[test]
fn a_session_exhausted_login_keeps_its_week() {
    let got = from(UsageState::SessionExhausted, Some(100.0), Some(62.0));
    assert_eq!(got, exhausted(Some(100.0), Some(62.0)));
    assert_eq!(got.headroom(), Some(0));
}

#[test]
fn a_weekly_exhausted_login_keeps_its_session() {
    let got = from(UsageState::WeeklyExhausted, Some(30.0), Some(100.0));
    assert_eq!(got, exhausted(Some(30.0), Some(100.0)));
    assert_eq!(got.headroom(), Some(0));
}

#[test]
fn the_other_window_is_none_when_the_report_has_none() {
    let got = from(UsageState::SessionExhausted, Some(100.0), None);
    assert_eq!(got, exhausted(Some(100.0), None));
    assert_eq!(got.headroom(), Some(0));
}

#[test]
fn an_exhausted_window_read_below_100_is_raised_to_100() {
    assert_eq!(
        from(UsageState::SessionExhausted, Some(98.0), Some(40.0)),
        exhausted(Some(100.0), Some(40.0))
    );
    assert_eq!(
        from(UsageState::WeeklyExhausted, Some(30.0), Some(99.6)),
        exhausted(Some(30.0), Some(100.0))
    );
}

#[test]
fn a_missing_exhausted_window_is_100() {
    assert_eq!(
        from(UsageState::SessionExhausted, None, Some(62.0)),
        exhausted(Some(100.0), Some(62.0))
    );
    assert_eq!(
        from(UsageState::WeeklyExhausted, Some(30.0), None),
        exhausted(Some(30.0), Some(100.0))
    );
}

#[test]
fn an_exhausted_window_that_is_not_finite_is_100() {
    for bad in [f64::INFINITY, f64::NEG_INFINITY, f64::NAN, -5.0] {
        assert_eq!(
            from(UsageState::SessionExhausted, Some(bad), Some(40.0)),
            exhausted(Some(100.0), Some(40.0)),
            "{bad}"
        );
        assert_eq!(
            from(UsageState::WeeklyExhausted, Some(30.0), Some(bad)),
            exhausted(Some(30.0), Some(100.0)),
            "{bad}"
        );
    }
}

#[test]
fn an_exhausted_window_above_100_is_kept() {
    assert_eq!(
        from(UsageState::SessionExhausted, Some(104.0), Some(40.0)),
        exhausted(Some(104.0), Some(40.0))
    );
}

#[test]
fn an_exhausted_login_with_a_low_figure_is_never_chosen() {
    // Listed first, with a week far lower than the measured login's.
    let spent = from(UsageState::SessionExhausted, Some(100.0), Some(5.0));
    let cands = [c("a-spent", spent), c("b-free", r(10.0, 60.0))];
    assert_eq!(
        decide(&settings(), &r(90.0, 0.0), &cands, None, NOW),
        swap("b-free", Reason::Threshold)
    );
    let only = [c("a-spent", exhausted(Some(0.0), Some(0.0)))];
    assert_eq!(
        decide(&settings(), &r(90.0, 0.0), &only, None, NOW),
        Decision::Alert,
        "the stored figures never make an exhausted login a target"
    );
}

#[test]
fn a_live_exhausted_login_with_a_low_figure_still_swaps() {
    let live = from(UsageState::WeeklyExhausted, Some(0.0), Some(100.0));
    assert_eq!(
        decide(&settings(), &live, &[c("spare", r(50.0, 50.0))], None, NOW),
        swap("spare", Reason::Threshold)
    );
    // Within the hold an exhausted live login is still a threshold swap.
    assert_eq!(
        decide(
            &settings(),
            &exhausted(Some(1.0), Some(1.0)),
            &[c("spare", r(50.0, 50.0))],
            Some(NOW - 10),
            NOW
        ),
        swap("spare", Reason::Threshold)
    );
}

// --- Issue #3284: the weekly figure of every model --------------------------

fn with_model_week(session: u32, all: u32, fable: Option<u32>) -> String {
    let mut text = format!(
        "Current session: {session}% used {RESET}\nCurrent week (all models): {all}% used {RESET}\n"
    );
    if let Some(f) = fable {
        text.push_str(&format!("Current week (Fable): {f}% used {RESET}\n"));
    }
    text
}

fn probed(name: &str, text: &str) -> Measured {
    let rep = crate::commands::profile::usage_parse::parse_usage(text, "", NOW);
    Measured {
        name: ProfileName::parse(name).unwrap(),
        reading: Reading::from_report(&rep),
        windows: Windows::from_report(&rep),
        spend_limit: false,
        unknown: false,
        live_elsewhere: false,
        model_unread: false,
        confirmed_first: false,
        short_session: false,
    }
}

#[test]
fn a_used_up_model_week_leaves_no_room_and_is_never_chosen() {
    let text = with_model_week(10, 87, Some(100));
    assert_eq!(read(&text).headroom(), Some(0));
    let full = probed("model-full", &text);
    let live = r(95.0, 0.0);
    let d = decide(&settings(), &live, std::slice::from_ref(&full), None, NOW);
    assert_ne!(d, swap("model-full", Reason::Threshold));
    assert_ne!(d, swap("model-full", Reason::Upgrade));
    let spare = probed("spare", &with_model_week(80, 80, None));
    assert_eq!(
        decide(&settings(), &live, &[full, spare], None, NOW),
        swap("spare", Reason::Threshold)
    );
}

#[test]
fn a_model_week_below_the_all_models_week_reads_as_before() {
    assert_eq!(read(&with_model_week(10, 60, Some(40))), r(10.0, 60.0));
}

#[test]
fn a_model_week_above_the_all_models_week_is_the_week_figure() {
    assert_eq!(read(&with_model_week(10, 60, Some(92))), r(10.0, 92.0));
}

#[test]
fn a_report_with_no_model_lines_reads_as_before() {
    assert_eq!(read(&with_model_week(10, 60, None)), r(10.0, 60.0));
}
