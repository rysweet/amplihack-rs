//! Issue #1621: when a later step goes back to the primary harness, and the
//! state file's round trip.

use super::state::{self, Return, State, returns};
use super::{Harness, Reason};

fn saved(reason: Reason, until: Option<i64>, login: Option<&str>) -> State {
    State::new(
        Harness::Claude,
        reason,
        until,
        login.map(str::to_string),
        1_000,
    )
}

#[test]
fn a_step_stays_on_the_overflow_harness_until_an_event() {
    let s = saved(Reason::NoReset, None, Some("a"));
    assert_eq!(returns(&s, 5_000, Some("a"), |_| false), None);
    let s = saved(Reason::ResetTooFar, Some(9_000), Some("a"));
    assert_eq!(returns(&s, 5_000, Some("a"), |_| false), None);
}

#[test]
fn the_deadline_passing_returns() {
    let s = saved(Reason::ResetTooFar, Some(5_000), Some("a"));
    assert_eq!(
        returns(&s, 5_000, Some("a"), |_| false),
        Some(Return::Reset)
    );
    assert_eq!(returns(&s, 4_999, Some("a"), |_| false), None);
}

#[test]
fn a_login_change_returns_only_when_both_readings_exist() {
    let s = saved(Reason::SpendLimit, None, Some("a"));
    assert_eq!(
        returns(&s, 5_000, Some("b"), |_| false),
        Some(Return::LoginChanged)
    );
    assert_eq!(returns(&s, 5_000, None, |_| false), None);
    let s = saved(Reason::SpendLimit, None, None);
    assert_eq!(returns(&s, 5_000, Some("b"), |_| false), None);
}

#[test]
fn a_login_with_room_returns_and_is_asked_from_when_the_step_left() {
    let s = saved(Reason::NoReset, None, Some("a"));
    let mut asked = None;
    let back = returns(&s, 5_000, Some("a"), |since| {
        asked = Some(since);
        true
    });
    assert_eq!(back, Some(Return::LoginRoom));
    assert_eq!(asked, Some(1_000));
}

#[test]
fn a_rejected_login_returns_on_a_login_change_alone() {
    let s = saved(Reason::LoginRejected, Some(2_000), Some("a"));
    assert_eq!(
        returns(&s, 5_000, Some("a"), |_| panic!("room is not asked")),
        None
    );
    assert_eq!(
        returns(&s, 5_000, Some("b"), |_| false),
        Some(Return::LoginChanged)
    );
}

#[test]
fn the_state_round_trips_privately_and_a_bad_file_is_no_state() {
    let (_lock, _log) = super::tests_target::quiet();
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(state::read(dir.path()), None);
    let s = saved(Reason::Credits, Some(7), Some("digest"));
    state::write(dir.path(), &s);
    assert_eq!(state::read(dir.path()), Some(s));
    let mode = std::fs::metadata(dir.path().join(state::STATE_FILE))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
    std::fs::write(dir.path().join(state::STATE_FILE), "not json").unwrap();
    assert_eq!(state::read(dir.path()), None);
    state::remove(dir.path());
    assert!(!dir.path().join(state::STATE_FILE).exists());
}
