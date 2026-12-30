//! Issues #2890, #2911 and #3997: a limit a step meets on the login it ran
//! under is handed to the next rotate cycle as a one-time event, and that
//! cycle reads the login as having no room.
//!
//! Contract:
//! - `step_block::note_limit(root, login, at, until, kind)` returns `()`.
//!   With a rotate ledger under `root` it writes one hand-off file naming
//!   the login and the limit kind, and one rotate-log line naming both. It
//!   takes no lock, never writes or creates the ledger and never panics.
//!   With no ledger it writes nothing under `root`.
//! - `overflow::decide_restricted`: a plan login (not an overflow profile)
//!   in the cycle's `no_room` set contributes `Reading::Exhausted { None,
//!   None }` and no windows, as the live login and as a candidate.

use super::decide::{Decision, Measured, Probed, Reading, Reason, Windows};
use super::ledger::{RotateLedger, RotateState};
use super::log::{Sink, msg};
use super::overflow::{OverflowInput, decide_overflow};
use super::settings::Settings;
use super::spend_blocks::{CREDIT_LIMIT, SESSION_LIMIT, SPEND_LIMIT, WEEK_LIMIT};
use super::step_block::{handoff, note_limit};
use crate::commands::profile::auto_switch::kit::State;
use crate::commands::profile::name::ProfileName;
use crate::commands::recipe::run::limit_patterns::LimitKind;
use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::time::Duration;

const NOW: i64 = 1_760_000_000;
const DAY: i64 = 86_400;
const WEEK: i64 = 7 * DAY;

fn n(s: &str) -> ProfileName {
    ProfileName::parse(s).unwrap()
}

struct Root {
    _tmp: tempfile::TempDir,
    path: PathBuf,
    rs: RotateState,
}

/// A private root with an existing, empty rotate ledger.
fn root() -> Root {
    let tmp = tempfile::tempdir().unwrap();
    fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let path = tmp.path().to_path_buf();
    let rs = RotateState::new(&path);
    rs.ensure().unwrap();
    rs.save_ledger(&RotateLedger {
        live: Some("login-bf".into()),
        ..RotateLedger::default()
    })
    .unwrap();
    Root {
        _tmp: tmp,
        path,
        rs,
    }
}

fn log_text(r: &Root) -> String {
    fs::read_to_string(&r.rs.log).unwrap_or_default()
}

/// What the next cycle reads from the hand-off folder.
fn read_events(r: &Root) -> handoff::Events {
    let mut out = Sink::new(None, false, true);
    handoff::apply_pending(&r.rs, NOW + 1, &mut out)
}

// --- the writer -----------------------------------------------------------------

#[test]
fn every_kind_is_handed_on_once_with_one_line_and_no_ledger_write() {
    for (kind, token) in [
        (LimitKind::Session, SESSION_LIMIT),
        (LimitKind::Weekly, WEEK_LIMIT),
        (LimitKind::Spend, SPEND_LIMIT),
        (LimitKind::Credits, CREDIT_LIMIT),
    ] {
        let r = root();
        let before = fs::read(&r.rs.ledger).unwrap();
        note_limit(&r.path, &n("login-bf"), NOW, Some(NOW + WEEK), kind);
        assert_eq!(fs::read(&r.rs.ledger).unwrap(), before, "{kind:?}");
        assert_eq!(handoff::pending(&r.rs).len(), 1, "{kind:?}");
        let line = msg::limit_noted(&n("login-bf"), token);
        let log = log_text(&r);
        assert_eq!(log.lines().count(), 1, "{kind:?}: {log}");
        assert_eq!(log.matches(&line).count(), 1, "{kind:?}: {log}");
        let events = read_events(&r);
        assert_eq!(events.get(&n("login-bf")).copied(), Some(token));
    }
}

#[test]
fn a_limit_with_no_stated_reset_is_handed_on_too() {
    for kind in [LimitKind::Session, LimitKind::Weekly, LimitKind::Spend] {
        let r = root();
        note_limit(&r.path, &n("login-bf"), NOW, None, kind);
        assert_eq!(handoff::pending(&r.rs).len(), 1, "{kind:?}");
    }
}

#[test]
fn two_limits_are_two_hand_offs_and_neither_touches_the_ledger() {
    let r = root();
    let before = fs::read(&r.rs.ledger).unwrap();
    note_limit(&r.path, &n("login-bf"), NOW, None, LimitKind::Spend);
    note_limit(&r.path, &n("other"), NOW, None, LimitKind::Weekly);
    assert_eq!(handoff::pending(&r.rs).len(), 2);
    assert_eq!(fs::read(&r.rs.ledger).unwrap(), before);
    assert_eq!(read_events(&r).len(), 2);
}

#[test]
fn a_missing_ledger_is_not_created_and_nothing_is_handed_on() {
    let tmp = tempfile::tempdir().unwrap();
    fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o700)).unwrap();
    for kind in [LimitKind::Session, LimitKind::Spend] {
        note_limit(tmp.path(), &n("login-bf"), NOW, Some(NOW + WEEK), kind);
    }
    let rs = RotateState::new(tmp.path());
    assert!(!rs.ledger.exists(), "the writer must not create a ledger");
    assert!(!rs.log.exists(), "nor a rotate log");
    assert!(handoff::pending(&rs).is_empty());
}

#[test]
fn a_held_lock_neither_delays_the_step_nor_stops_the_hand_off() {
    let r = root();
    let state = State::new(&r.rs.root).unwrap();
    let _held = state
        .try_lock(Duration::from_secs(1))
        .unwrap()
        .expect("the test takes the lock first");
    let ledger_before = fs::read(&r.rs.ledger).unwrap();
    let started = std::time::Instant::now();
    note_limit(
        &r.path,
        &n("login-bf"),
        NOW,
        Some(NOW + WEEK),
        LimitKind::Spend,
    );
    assert!(started.elapsed() < Duration::from_secs(5), "no lock wait");
    assert_eq!(fs::read(&r.rs.ledger).unwrap(), ledger_before);
    assert_eq!(handoff::pending(&r.rs).len(), 1, "one hand-off waits");
}

#[test]
fn an_unreadable_ledger_is_left_alone() {
    let r = root();
    fs::write(&r.rs.ledger, b"{ not json").unwrap();
    fs::set_permissions(&r.rs.ledger, fs::Permissions::from_mode(0o600)).unwrap();
    note_limit(
        &r.path,
        &n("login-bf"),
        NOW,
        Some(NOW + WEEK),
        LimitKind::Spend,
    );
    assert_eq!(fs::read(&r.rs.ledger).unwrap(), b"{ not json");
}

#[test]
fn a_symlinked_ledger_is_not_followed() {
    let r = root();
    let target = r.path.join("elsewhere.json");
    fs::write(&target, b"original").unwrap();
    fs::remove_file(&r.rs.ledger).unwrap();
    std::os::unix::fs::symlink(&target, &r.rs.ledger).unwrap();
    note_limit(
        &r.path,
        &n("login-bf"),
        NOW,
        Some(NOW + WEEK),
        LimitKind::Spend,
    );
    assert_eq!(fs::read(&target).unwrap(), b"original");
}

#[test]
fn the_lines_carry_only_a_name_and_a_closed_kind() {
    // The message the step read never reaches the log: the writer takes no
    // text, so an escape sequence or newline in agent output cannot appear.
    for token in [SESSION_LIMIT, WEEK_LIMIT, SPEND_LIMIT, CREDIT_LIMIT] {
        for line in [
            msg::limit_noted(&n("login-bf"), token),
            msg::limit_not_noted(&n("login-bf"), token, "hand-off not written"),
            msg::limit_event(&n("login-bf"), token),
        ] {
            assert!(!line.contains('\n') && !line.contains('\u{1b}'), "{line}");
            assert!(line.contains("login-bf"), "{line}");
            assert!(!line.to_ascii_lowercase().contains("block"), "{line}");
        }
    }
}

// --- the cycle reads the event as "no room" -----------------------------------------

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

fn healthy(session: f64, week: f64) -> Probed {
    Probed {
        reading: Reading::Measured { session, week },
        windows: Windows::default(),
        spend_limit: false,
        unknown: false,
        still_running: false,
        observed_at: None,
        carried: false,
        passive: false,
        text: false,
    }
}

fn cand(name: &str, p: &Probed) -> Measured {
    Measured {
        name: n(name),
        reading: p.reading,
        windows: p.windows.clone(),
        spend_limit: p.spend_limit,
        unknown: p.unknown,
        live_elsewhere: false,
        model_unread: false,
        confirmed_first: false,
        short_session: false,
    }
}

fn cycle(live: &str, live_p: &Probed, cands: &[Measured], no_room: &[&str]) -> Decision {
    decide(live, live_p, cands, no_room, None)
}

fn decide(
    live: &str,
    live_p: &Probed,
    cands: &[Measured],
    no_room: &[&str],
    swapped_at: Option<i64>,
) -> Decision {
    let live_name = n(live);
    let no_room: BTreeSet<ProfileName> = no_room.iter().map(|s| n(s)).collect();
    decide_overflow(&OverflowInput {
        settings: &settings(),
        live_name: Some(&live_name),
        live: live_p,
        candidates: cands,
        unmeasured_plan: &[],
        refused: &[],
        overflow: &[],
        no_room: &no_room,
        live_projected: None,
        regains_first: None,
        live_counted: false,
        swapped_at,
        now: NOW,
    })
    .decision
}

#[test]
fn a_healthy_live_login_with_no_event_stays() {
    let live = healthy(10.0, 10.0);
    let c = [cand("b", &healthy(20.0, 20.0))];
    assert_eq!(cycle("a", &live, &c, &[]), Decision::Stay);
}

#[test]
fn a_live_login_with_an_event_swaps_to_a_login_with_room() {
    // The probe cannot see the spend limit, so the reading is healthy.
    let live = healthy(10.0, 10.0);
    let c = [cand("b", &healthy(20.0, 20.0))];
    let d = cycle("a", &live, &c, &["a"]);
    assert!(
        matches!(&d, Decision::Swap { to, .. } if to.as_str() == "b"),
        "{d:?}"
    );
}

#[test]
fn a_candidate_with_an_event_is_not_chosen_even_with_the_most_room() {
    let live = healthy(90.0, 50.0);
    let c = [
        cand("limited", &healthy(0.0, 0.0)),
        cand("free", &healthy(40.0, 40.0)),
    ];
    let d = cycle("a", &live, &c, &["limited"]);
    assert!(
        matches!(&d, Decision::Swap { to, .. } if to.as_str() == "free"),
        "{d:?}"
    );
}

#[test]
fn the_next_cycle_without_the_event_decides_from_the_reading() {
    let live = healthy(90.0, 50.0);
    let c = [cand("limited", &healthy(0.0, 0.0))];
    let with = cycle("a", &live, &c, &["limited"]);
    assert!(
        !matches!(&with, Decision::Swap { to, .. } if to.as_str() == "limited"),
        "{with:?}"
    );
    let after = cycle("a", &live, &c, &[]);
    assert!(
        matches!(&after, Decision::Swap { to, .. } if to.as_str() == "limited"),
        "{after:?}"
    );
}

#[test]
fn a_live_login_with_an_event_and_no_login_to_go_to_does_not_swap() {
    let live = healthy(10.0, 10.0);
    let d = cycle("a", &live, &[], &["a"]);
    assert!(matches!(d, Decision::Alert | Decision::Stay), "{d:?}");
}

#[test]
fn a_live_login_with_an_event_is_not_swapped_onto_another_with_one() {
    let live = healthy(10.0, 10.0);
    let c = [cand("b", &healthy(0.0, 0.0))];
    let d = cycle("a", &live, &c, &["a", "b"]);
    assert!(!matches!(d, Decision::Swap { .. }), "{d:?}");
}

#[test]
fn the_swap_off_a_login_with_an_event_is_not_held_by_the_swap_hold() {
    // The login cannot be used at all, so the usual hold after a swap
    // must not keep the cycle on it. (`swapped_at` is recent here.)
    let live = healthy(10.0, 10.0);
    let c = [cand("b", &healthy(20.0, 20.0))];
    let d = decide("a", &live, &c, &["a"], Some(NOW - 10));
    assert!(
        matches!(&d, Decision::Swap { to, reason } if to.as_str() == "b" && *reason != Reason::OverflowIn),
        "{d:?}"
    );
}
