//! Issue #3849: `profile usage` names a hand exclusion and an expired or
//! absent stored sign-in apart, in `STATE` (text and JSON), in the table's
//! `SESSION` cell and in the bar view.
//!
//! The rows are built from the probes the readers return:
//! - a listed login read with its usable stored token (`Probe::direct`'s
//!   row with `excluded` set);
//! - a listed login whose stored token is expired or absent
//!   (`Probe::not_refreshed`);
//! - an unlisted login whose direct read stopped on an expired token it may
//!   not refresh, with no fallback (`Probe::direct_error`).
//!
//! The tests check state values, that a cell holds its row's `STATE` word
//! and not the list's, and compare cells with the text the code gives each
//! condition; they pin no wording.

use super::tests_usage_cmd::row;
use super::usage_cmd::{EXCLUDED_CELL, Probe, Row, render_json, render_table, state_label};
use super::usage_direct::reason::{EXPIRED, NO_TOKEN};
use super::usage_excluded::{SIGN_IN_ENDED, SIGN_IN_EXPIRED, cell, sign_in_cell};
use super::usage_parse::{UsageReport, UsageState, UsageWindow};
use super::usage_source::Source;
use super::usage_view::{TimeView, render_bars};

fn window(label: &str, pct: f64) -> UsageWindow {
    UsageWindow {
        observed_at: None,
        label: label.to_string(),
        used_percentage: pct,
        resets_text: None,
        resets_at: None,
    }
}

fn read_report() -> UsageReport {
    UsageReport {
        state: UsageState::Ok,
        session: Some(window("session", 30.0)),
        week_all: Some(window("all models", 40.0)),
        week_models: Vec::new(),
        session_limit: true,
        observed_at: None,
    }
}

fn from_probe(name: &str, p: Probe, excluded: bool) -> Row {
    let mut r = row(name, p.report);
    r.error = p.error;
    r.source = p.source;
    r.direct_failure = p.direct_failure;
    r.spend = p.spend;
    r.excluded = excluded;
    r
}

/// A listed login whose usage was read with its usable stored token.
fn listed_usable(name: &str) -> Row {
    let mut r = row(name, read_report());
    r.excluded = true;
    r
}

/// A listed login whose stored token is expired or absent (`cause`).
fn listed_unusable(name: &str, cause: &'static str) -> Row {
    from_probe(name, Probe::not_refreshed(cause), true)
}

/// A listed login that was not read at all.
fn listed_not_probed(name: &str) -> Row {
    from_probe(name, Probe::excluded(), true)
}

/// An unlisted login whose direct read stopped on an expired token.
fn unlisted_expired(name: &str) -> Row {
    from_probe(name, Probe::direct_error(EXPIRED), false)
}

fn json_states(rows: &[Row]) -> Vec<(String, String)> {
    let v: serde_json::Value = serde_json::from_str(&render_json(rows)).unwrap();
    v.as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["profile"].as_str().unwrap().to_string(),
                r["state"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

fn line_of<'a>(out: &'a str, name: &str) -> &'a str {
    out.lines()
        .find(|l| l.split_whitespace().next() == Some(name))
        .unwrap_or_else(|| panic!("no line for {name}: {out}"))
}

#[test]
fn listed_usable_listed_expired_and_unlisted_expired_each_give_their_own_state() {
    let usable = listed_usable("alpha");
    let listed = listed_unusable("bravo", EXPIRED);
    let unlisted = unlisted_expired("charlie");
    assert_eq!(state_label(&usable), "excluded");
    assert_eq!(state_label(&listed), SIGN_IN_EXPIRED);
    assert_eq!(state_label(&unlisted), SIGN_IN_EXPIRED);
    assert_ne!(SIGN_IN_EXPIRED, "excluded");
    assert_ne!(SIGN_IN_EXPIRED, UsageState::Error.as_str());
}

/// The same state an unlisted login with the same file gets: a
/// `claudeAiOauth` object with no token ends the login.
#[test]
fn a_listed_login_with_no_stored_sign_in_gets_the_unlisted_state() {
    assert_eq!(
        state_label(&listed_unusable("bravo", NO_TOKEN)),
        SIGN_IN_ENDED
    );
}

/// The unlisted rule applies only to a row whose source is `direct`. A row
/// read through the `claude` fallback, whose output was not recognised
/// after the direct read stopped on an expired token, keeps the state that
/// read gave.
#[test]
fn an_unlisted_row_read_through_the_fallback_keeps_its_own_state() {
    let mut r = unlisted_expired("charlie");
    r.source = Some(Source::Fallback);
    assert_eq!(state_label(&r), UsageState::Error.as_str());
    assert_eq!(cell(&r), None);
}

/// An ended sign-in cannot be refreshed, so it takes precedence over an
/// expired token, in `STATE` and in the cell.
#[test]
fn an_ended_sign_in_takes_precedence_over_an_expired_token() {
    let mut r = unlisted_expired("charlie");
    r.sign_in_ended = true;
    assert_eq!(state_label(&r), SIGN_IN_ENDED);
    assert!(
        cell(&r).is_none_or(|c| !c.contains(SIGN_IN_EXPIRED)),
        "{:?}",
        cell(&r)
    );
}

#[test]
fn a_listed_login_that_was_not_read_stays_excluded() {
    assert_eq!(state_label(&listed_not_probed("delta")), "excluded");
}

#[test]
fn the_json_state_values_follow_the_same_rule() {
    let rows = vec![
        listed_usable("alpha"),
        listed_unusable("bravo", EXPIRED),
        unlisted_expired("charlie"),
        listed_unusable("echo", NO_TOKEN),
        listed_not_probed("delta"),
    ];
    let states = json_states(&rows);
    let state = |n: &str| {
        states
            .iter()
            .find(|(p, _)| p == n)
            .map(|(_, s)| s.as_str())
            .unwrap_or_else(|| panic!("no {n}: {states:?}"))
    };
    assert_eq!(state("alpha"), "excluded");
    assert_eq!(state("bravo"), SIGN_IN_EXPIRED);
    assert_eq!(state("charlie"), SIGN_IN_EXPIRED);
    assert_eq!(state("echo"), SIGN_IN_ENDED);
    assert_eq!(state("delta"), "excluded");
}

#[test]
fn the_session_cell_and_the_bar_span_name_the_sign_in_listed_or_not() {
    let rows = vec![
        listed_unusable("bravo", EXPIRED),
        unlisted_expired("charlie"),
        listed_not_probed("delta"),
    ];
    let expired = sign_in_cell(EXPIRED);
    for out in [
        render_table(&rows),
        render_bars(&rows, &TimeView::Utc, false),
    ] {
        for (name, r) in [("bravo", &rows[0]), ("charlie", &rows[1])] {
            let l = line_of(&out, name);
            assert!(l.contains(state_label(r)), "{name}: {l}");
            assert!(!l.contains("excluded"), "{name}: {l}");
            assert_eq!(l.matches(&expired).count(), 1, "once: {l}");
        }
        assert!(line_of(&out, "delta").contains(EXCLUDED_CELL), "{out}");
    }
}

#[test]
fn an_expired_and_an_absent_sign_in_have_different_cells() {
    assert_ne!(sign_in_cell(EXPIRED), sign_in_cell(NO_TOKEN));
    assert_ne!(sign_in_cell(EXPIRED), EXCLUDED_CELL);
    assert_ne!(sign_in_cell(NO_TOKEN), EXCLUDED_CELL);
}
