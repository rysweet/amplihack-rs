//! Issue #3994 (d): current clients write untimed lines (`last-prompt`,
//! `api-request-route`, `cost-state`) after the limit error when a session
//! ends, and a print-mode session ends while its hook starts. The hook's
//! stop time now comes from the last timed line, so such a stop on the live
//! login of a `~/.claude` session is handed to the rotator. A print-mode
//! stop that is still not handed on names the unmet condition in `detail`.
//! The transcripts are temporary files of the test's own making.
use super::*;
use amplihack_hooks::limit_resume::decide::stop_text;
use amplihack_hooks::limit_resume::{
    LIVE_LOGIN_UNKNOWN, NO_STOP_TIME, NOT_HANDED_ON, OUTGOING_LOGIN,
};
use std::fs;
use std::os::unix::fs::PermissionsExt;

const STOP: &str = "You've hit your session limit · resets 5pm (UTC)";

/// `t` as an RFC 3339 UTC time with whole seconds.
fn rfc(t: i64) -> String {
    chrono::DateTime::from_timestamp(t, 0)
        .unwrap()
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// A transcript ending as a print-mode session's does after a limit error:
/// the timed error line, then three untimed closing lines.
fn transcript(timed: bool) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("t.jsonl");
    let mut body = String::new();
    if timed {
        body += &format!(
            "{{\"type\":\"user\",\"timestamp\":\"{}\"}}\n",
            rfc(START - 40)
        );
        body += &format!(
            "{{\"type\":\"assistant\",\"timestamp\":\"{}\",\"isApiErrorMessage\":true}}\n",
            rfc(START - 2)
        );
    }
    body += "{\"type\":\"last-prompt\",\"sessionId\":\"s\"}\n";
    body += "{\"type\":\"api-request-route\",\"sessionId\":\"s\"}\n";
    body += "{\"type\":\"cost-state\",\"sessionId\":\"s\"}\n";
    fs::write(&p, body).unwrap();
    fs::set_permissions(&p, fs::Permissions::from_mode(0o600)).unwrap();
    (dir, p)
}

fn payload(transcript: &Path) -> HookInput {
    input(json!({
        "hook_event_name": "StopFailure",
        "session_id": "s",
        "error": "rate_limit",
        "last_assistant_message": STOP,
        "transcript_path": transcript,
    }))
}

/// An unsupervised print-mode session on `~/.claude`, live login `work`,
/// whose stop time comes from its transcript.
fn print_mode() -> Fake {
    Fake {
        home_session: true,
        interactive: false,
        supervised: false,
        read_transcript: true,
        ..Fake::with_pane()
    }
}

#[test]
fn a_print_mode_stop_whose_transcript_ends_untimed_is_handed_on() {
    let (_d, t) = transcript(true);
    let mut d = print_mode();
    let out = run_with(&payload(&t), &mut d);
    assert_eq!(
        d.notes,
        [("work".to_string(), stop_text(Some(STOP), None))],
        "the stop is handed on for the live login"
    );
    // As in #3977: a handed-on print-mode stop waits for the move.
    assert_eq!(out, Outcome::NoCapacityTimeout);
    assert_eq!(d.key_attempts, 0);
}

#[test]
fn a_transcript_with_no_timed_line_is_not_handed_on_and_says_so() {
    let (_d, t) = transcript(false);
    let mut d = print_mode();
    let out = run_with(&payload(&t), &mut d);
    assert_eq!(out, Outcome::WatchLost);
    assert!(d.notes.is_empty(), "notes: {:?}", d.notes);
    assert_eq!(d.outcomes(), [Outcome::WatchLost]);
    assert_eq!(d.last_log().detail.as_deref(), Some(NO_STOP_TIME));
}

#[test]
fn each_unmet_condition_is_named_and_no_decision_changes() {
    let (_d, t) = transcript(true);
    // No live login in the ledger.
    let mut d = Fake {
        cycle: None,
        ..print_mode()
    };
    assert_eq!(run_with(&payload(&t), &mut d), Outcome::WatchLost);
    assert!(d.notes.is_empty());
    assert_eq!(d.last_log().detail.as_deref(), Some(LIVE_LOGIN_UNKNOWN));
    // A swap after the stop: the session stopped on the outgoing login.
    let mut d = Fake {
        cycle: Some(ledger("spare")),
        swap: Some(record_at(1, -1, 12, 40)),
        ..print_mode()
    };
    assert_eq!(run_with(&payload(&t), &mut d), Outcome::WatchLost);
    assert!(d.notes.is_empty());
    assert_eq!(d.last_log().detail.as_deref(), Some(OUTGOING_LOGIN));
}

#[test]
fn other_print_mode_stops_keep_not_interactive() {
    use amplihack_hooks::limit_resume::move_resume::NOT_INTERACTIVE;
    let (_d, t) = transcript(false);
    // Not on `~/.claude`, or supervised: nothing names a hand-off rule.
    for d in [
        Fake {
            home_session: false,
            ..print_mode()
        },
        Fake {
            supervised: true,
            ..print_mode()
        },
    ] {
        let mut d = d;
        assert_eq!(run_with(&payload(&t), &mut d), Outcome::WatchLost);
        assert_eq!(d.last_log().detail.as_deref(), Some(NOT_INTERACTIVE));
    }
}

#[test]
fn the_unmet_words_are_fixed_and_in_the_log_character_set() {
    for word in NOT_HANDED_ON {
        assert!(
            word.bytes().all(|b| b.is_ascii_lowercase() || b == b'-'),
            "{word}"
        );
        assert_eq!(
            amplihack_hooks::limit_resume::log::sanitize(word),
            word,
            "{word}"
        );
    }
}
