//! Issue #3392: a session on `~/.claude` that stops at a usage limit on the
//! rotator's live login hands the stop to the rotator once, after the hook
//! has armed its watches and before its first read. The stand-in rotator
//! answers that hand-off with a swap onto a login with room, and the hook
//! then types the resume keys into the session's pane: the whole chain from
//! the limit stop to the move to the resumed session, with stand-ins for
//! both the hand-off and the rotator: the real start is tested in
//! `src/limit_note.rs` and the real command in the CLI's
//! `issue_3392_shared_login.rs`. A session on a
//! profile directory, or one that stopped on the login the rotator has
//! already left, or one whose stop time the transcript does not give, hands
//! nothing over. Uses the event-scripted fake.
use super::*;
use amplihack_hooks::limit_resume::NOTE_NOT_STARTED;
use amplihack_hooks::limit_resume::decide::{home_session, stop_text};
use std::ffi::OsStr;

const STOP: &str = "You've hit your session limit · resets 5pm (UTC)";

/// A session on `~/.claude` with a proved pane, which stopped a moment
/// before the hook started, whose rotator moves to a login with room only
/// when the stop is handed to it.
fn home_with_rotator() -> Fake {
    Fake {
        home_session: true,
        stop: Some(START - 5),
        swap_on_note: Some(fresh(2)),
        ..Fake::with_pane()
    }
}

#[test]
fn a_limit_stop_on_the_live_login_moves_the_rotator_and_resumes_the_pane() {
    let mut d = home_with_rotator();
    let out = run_with(&limit_input("s", STOP), &mut d);
    assert_eq!(out, Outcome::ResumedKeys);
    assert_eq!(d.notes.len(), 1, "the stop is handed over once");
    assert_eq!(d.notes[0].0, "work", "for the live login");
    assert_eq!(d.notes[0].1, stop_text(Some(STOP), None));
    assert_eq!(
        d.keys,
        RESUME_KEYS.to_vec(),
        "the resume keys reach the pane"
    );
    assert_eq!(d.last_log().swap_seq, Some(2));
    // Armed first, so the swap the hand-off brings cannot be missed.
    let arm = d.guard.order.iter().position(|o| o == "arm");
    let note = d.guard.order.iter().position(|o| o == "note");
    assert!(arm.is_some() && arm < note, "order: {:?}", d.guard.order);
}

#[test]
fn without_the_hand_off_no_swap_comes_and_nothing_is_typed() {
    // The same stop in a session whose login is a profile directory.
    let mut d = Fake {
        home_session: false,
        ..home_with_rotator()
    };
    let out = run_with(&limit_input("s", STOP), &mut d);
    assert_eq!(out, Outcome::NoCapacityTimeout);
    assert!(d.notes.is_empty());
    assert!(d.keys.is_empty());
}

#[test]
fn a_stop_on_the_login_the_rotator_already_left_is_not_handed_over() {
    // The swap seen at the start falls after the stop: the session stopped
    // on the outgoing login, and that swap itself resumes it.
    let mut d = Fake {
        stop: Some(START - 300),
        swap: Some(record_at(1, -60, 12, 40)),
        cycle: Some(ledger("spare")),
        ..home_with_rotator()
    };
    let out = run_with(&limit_input("s", STOP), &mut d);
    assert_eq!(out, Outcome::ResumedKeys);
    assert!(d.notes.is_empty(), "notes: {:?}", d.notes);
}

#[test]
fn a_stop_with_no_stop_time_is_not_handed_over() {
    // Without the transcript's stop time the hook cannot tell whether the
    // session stopped on the live login or on one the rotator just left.
    let mut d = Fake {
        stop: None,
        ..home_with_rotator()
    };
    let out = run_with(&limit_input("s", STOP), &mut d);
    assert_eq!(out, Outcome::NoCapacityTimeout);
    assert!(d.notes.is_empty(), "notes: {:?}", d.notes);
    assert!(d.keys.is_empty());
}

#[test]
fn only_the_last_message_is_handed_over_when_there_is_one() {
    let mut d = home_with_rotator();
    let stop = input(json!({
        "hook_event_name": "StopFailure",
        "session_id": "s",
        "error": "rate_limit",
        "error_details": "a detail line",
        "last_assistant_message": STOP,
    }));
    run_with(&stop, &mut d);
    assert_eq!(d.notes.len(), 1);
    assert_eq!(d.notes[0].1, STOP);
}

#[test]
fn a_failed_hand_off_is_logged_and_the_wait_goes_on() {
    let mut d = Fake {
        note_fails: Some(NOTE_NOT_STARTED),
        ..home_with_rotator()
    }
    .then(Act::Swap(fresh(2)));
    let out = run_with(&limit_input("s", STOP), &mut d);
    assert_eq!(out, Outcome::ResumedKeys);
    assert_eq!(
        d.outcomes(),
        [Outcome::LimitNoteFailed, Outcome::ResumedKeys]
    );
    assert_eq!(d.logs[0].detail.as_deref(), Some(NOTE_NOT_STARTED));
}

#[test]
fn only_a_session_on_home_dot_claude_is_on_the_live_login() {
    let home = Path::new("/home/u");
    assert!(home_session(None, Some(home)));
    assert!(home_session(Some(OsStr::new("")), Some(home)));
    assert!(home_session(
        Some(OsStr::new("/home/u/.claude")),
        Some(home)
    ));
    assert!(home_session(
        Some(OsStr::new("/home/u/.claude/")),
        Some(home)
    ));
    assert!(!home_session(
        Some(OsStr::new("/home/u/.amplihack/claude-profiles/work")),
        Some(home)
    ));
    assert!(!home_session(Some(OsStr::new("/home/u/.claude")), None));
}

#[cfg(unix)]
#[test]
fn a_session_on_a_symlink_to_home_dot_claude_is_on_the_live_login() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    std::fs::create_dir_all(tmp.path().join("profile")).unwrap();
    let link = tmp.path().join("link");
    std::os::unix::fs::symlink(home.join(".claude"), &link).unwrap();
    assert!(home_session(Some(link.as_os_str()), Some(&home)));
    let other = tmp.path().join("profile");
    assert!(!home_session(Some(other.as_os_str()), Some(&home)));
}
