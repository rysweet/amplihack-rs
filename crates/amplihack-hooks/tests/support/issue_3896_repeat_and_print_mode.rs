//! Issue #3896: a limit stop on the live login of a `~/.claude` session is
//! handed to the rotator in two more cases, by the rules of #3392: when the
//! guard reads the delivery as a duplicate, and when the session is
//! print-mode. A repeat still ends as `duplicate`, with nothing armed,
//! waited on or recorded. Issue #3977: a print-mode stop that is handed on
//! now waits for the move (`issue_3977_print_mode_waits`), and one that is
//! not still ends as `watch-lost` with `not-interactive`. A
//! stop on an outgoing login, a session not on `~/.claude`, a stop with no
//! stop time, a stop that is not a limit and `stop_hook_active` hand
//! nothing on in either case. A stop on an outgoing login hands nothing on
//! in print mode when the guard cannot read the session's last resume
//! either: the print-mode hand-off runs before that failure is acted on. A
//! print-mode session that runs as a step under amplihack's supervisor
//! hands nothing on either: its launcher records the limit by the step's
//! own rules (#3702, #3817). Uses the event-scripted fake.
use super::*;
use amplihack_hooks::limit_resume::NOTE_NOT_STARTED;
use amplihack_hooks::limit_resume::decide::stop_text;

const STOP: &str = "You've hit your Fable limit · resets 5pm (UTC)";

/// A session on `~/.claude` with a proved pane, which stopped a moment
/// before the hook started on the live login `work`, with no swap record.
fn on_home() -> Fake {
    Fake {
        home_session: true,
        stop: Some(START - 5),
        ..Fake::with_pane()
    }
}

/// Marks the event for `login` as handled, as a first delivery handled by
/// any release leaves it.
fn seen_on(d: &mut Fake, login: &str) {
    let key = event_key("s", Some("rate_limit"), None, Some(STOP), Some(login));
    d.guard.events.insert(key);
}

/// A repeat delivery of the stop on the live login.
fn repeat() -> Fake {
    let mut d = on_home();
    seen_on(&mut d, "work");
    d
}

/// A print-mode session's stop on the live login.
fn print_mode() -> Fake {
    Fake {
        interactive: false,
        ..on_home()
    }
}

fn assert_ended_without_waiting(d: &Fake) {
    assert_eq!(d.arms, 0, "no watch armed");
    assert!(d.waits.is_empty(), "no wait");
    assert_eq!(d.guard.prepared, 0, "prepare not reached");
    assert_eq!(d.key_attempts, 0, "no key sent");
    assert!(!d.guard.order.iter().any(|o| o == "commit"), "no commit");
}

#[test]
fn a_repeat_delivery_hands_the_stop_on_once_and_ends_as_a_duplicate() {
    let mut d = repeat();
    let out = run_with(&limit_input("s", STOP), &mut d);
    assert_eq!(out, Outcome::Duplicate);
    assert_eq!(out.exit_code(), 0);
    assert_eq!(
        d.notes,
        [("work".to_string(), stop_text(Some(STOP), None))],
        "the stop is handed on once, for the live login"
    );
    assert_ended_without_waiting(&d);
    assert_eq!(d.outcomes(), [Outcome::Duplicate]);
}

#[test]
fn each_repeat_delivery_hands_the_same_stop_on_and_none_waits() {
    // Every delivery hands the stop on. `note-limit` keeps a record that
    // already stands as it is, with no second line: the CLI test
    // `a_standing_record_is_kept_as_it_is_with_no_second_line` covers the
    // ledger staying unchanged.
    let mut d = repeat();
    for i in 0..3 {
        d.restart_at(START + 60 * i);
        let out = run_with(&limit_input("s", STOP), &mut d);
        assert_eq!(out, Outcome::Duplicate, "delivery {i}");
    }
    let first = ("work".to_string(), stop_text(Some(STOP), None));
    assert_eq!(d.notes, [first.clone(), first.clone(), first]);
    assert_ended_without_waiting(&d);
    assert_eq!(d.outcomes(), [Outcome::Duplicate; 3]);
}

#[test]
fn a_print_mode_stop_on_the_live_login_is_handed_on_once_and_waits() {
    // Issue #3977: with no swap the wait runs to its deadline.
    let mut d = print_mode();
    let out = run_with(&limit_input("s", STOP), &mut d);
    assert_eq!(out, Outcome::NoCapacityTimeout);
    assert_eq!(d.arms, 1, "one watch armed");
    assert_eq!(d.key_attempts, 0);
    assert_eq!(d.notes, [("work".to_string(), stop_text(Some(STOP), None))]);
}

#[test]
fn a_supervised_print_mode_stop_hands_nothing_on_and_ends_at_once() {
    // The launcher marks a supervised step's session; its own limit path
    // records the stop. A hand-off that would fail shows that none is even
    // tried: no `limit-note-failed` line precedes the run's own.
    let mut d = Fake {
        supervised: true,
        note_fails: Some(NOTE_NOT_STARTED),
        ..print_mode()
    };
    let out = run_with(&limit_input("s", STOP), &mut d);
    assert_limit_ended_at_once(out, &d);
    assert!(d.notes.is_empty(), "notes: {:?}", d.notes);
    assert!(
        !d.guard.order.iter().any(|o| o == "note"),
        "no hand-off tried"
    );
}

#[test]
fn an_unsupervised_print_mode_stop_is_handed_on_and_woken_by_exit_2() {
    let mut d = Fake {
        supervised: false,
        ..print_mode().then(Act::Swap(fresh(1)))
    };
    let out = run_with(&limit_input("s", STOP), &mut d);
    assert_eq!(out, Outcome::NotResumed);
    assert_eq!(out.exit_code(), 2);
    assert_eq!(d.key_attempts, 0, "print mode has no screen");
    assert_eq!(d.notes, [("work".to_string(), stop_text(Some(STOP), None))]);
}

#[test]
fn the_supervision_marker_changes_only_the_print_mode_hand_off() {
    // An interactive session is read as interactive whatever its
    // environment carries, and the marker is read only for one that is
    // not: a repeat delivery and a session that waits hand on as before.
    let mut d = Fake {
        supervised: true,
        ..repeat()
    };
    assert_eq!(
        run_with(&limit_input("s", STOP), &mut d),
        Outcome::Duplicate
    );
    assert_eq!(d.notes, [("work".to_string(), stop_text(Some(STOP), None))]);

    let mut d = Fake {
        supervised: true,
        ..on_home().then(Act::Swap(fresh(1)))
    };
    run_with(&limit_input("s", STOP), &mut d);
    assert_eq!(d.arms, 1, "the session waits");
    assert_eq!(d.notes, [("work".to_string(), stop_text(Some(STOP), None))]);
}

#[test]
fn stops_the_rule_excludes_hand_nothing_on_in_either_case() {
    let stop = |error: &str, active: bool| {
        input(json!({
            "hook_event_name": "StopFailure",
            "session_id": "s",
            "error": error,
            "last_assistant_message": STOP,
            "stop_hook_active": active,
        }))
    };
    let limit = stop("rate_limit", false);
    let not_limit = stop(NOT_LIMIT_ERRORS[0], false);
    let active = stop("rate_limit", true);
    // The swap seen at the start falls after the stop: the session stopped
    // on the outgoing login `work`, and the live login is `spare`.
    let outgoing: fn(Fake) -> Fake = |d| Fake {
        cycle: Some(ledger("spare")),
        stop: Some(START - 300),
        swap: Some(record_at(1, -60, 12, 40)),
        ..d
    };
    let elsewhere: fn(Fake) -> Fake = |d| Fake {
        home_session: false,
        ..d
    };
    let no_stop_time: fn(Fake) -> Fake = |d| Fake { stop: None, ..d };
    let same: fn(Fake) -> Fake = |d| d;
    type Case<'a> = (&'a str, fn(Fake) -> Fake, &'a HookInput, [Outcome; 2]);
    let (dup, lost) = (Outcome::Duplicate, Outcome::WatchLost);
    let cases: [Case; 5] = [
        ("outgoing login", outgoing, &limit, [dup, lost]),
        ("profile directory", elsewhere, &limit, [dup, lost]),
        ("no stop time", no_stop_time, &limit, [dup, lost]),
        ("not a limit", same, &not_limit, [Outcome::NotLimit; 2]),
        ("hook active", same, &active, [Outcome::StopHookActive; 2]),
    ];
    for (name, shape, payload, [on_repeat, in_print_mode]) in cases {
        let mut d = shape(on_home());
        // The event is keyed on the login the session stopped on.
        seen_on(&mut d, "work");
        assert_eq!(run_with(payload, &mut d), on_repeat, "{name}, repeat");
        assert!(d.notes.is_empty(), "{name}, repeat: {:?}", d.notes);
        assert_ended_without_waiting(&d);

        let mut d = shape(print_mode());
        assert_eq!(
            run_with(payload, &mut d),
            in_print_mode,
            "{name}, print mode"
        );
        assert!(d.notes.is_empty(), "{name}, print mode: {:?}", d.notes);
        assert_ended_without_waiting(&d);
    }
}

#[test]
fn a_failed_hand_off_is_logged_before_the_runs_own_outcome() {
    let mut d = Fake {
        note_fails: Some(NOTE_NOT_STARTED),
        ..repeat()
    };
    let out = run_with(&limit_input("s", STOP), &mut d);
    assert_eq!(out, Outcome::Duplicate);
    assert_eq!(d.outcomes(), [Outcome::LimitNoteFailed, Outcome::Duplicate]);
    assert_eq!(d.logs[0].detail.as_deref(), Some(NOTE_NOT_STARTED));
    assert_ended_without_waiting(&d);

    let mut d = Fake {
        note_fails: Some(NOTE_NOT_STARTED),
        ..print_mode()
    };
    // Issue #3977: the print-mode run goes on to its wait, as one that is
    // interactive does.
    let out = run_with(&limit_input("s", STOP), &mut d);
    assert_eq!(out, Outcome::NoCapacityTimeout);
    assert_eq!(
        d.outcomes(),
        [Outcome::LimitNoteFailed, Outcome::NoCapacityTimeout]
    );
    assert_eq!(d.logs[0].detail.as_deref(), Some(NOTE_NOT_STARTED));
    assert!(d.guard_is_empty(), "nothing recorded");
}

#[test]
fn a_repeat_of_a_stop_on_an_outgoing_login_hands_nothing_on() {
    // `issue_2235_a_later_copy_of_the_same_stop_is_a_duplicate`, in a
    // session on `~/.claude`: neither delivery stopped on the live login.
    let mut d = Fake {
        home_session: true,
        cycle: Some(ledger("spare")),
        stop: Some(START - 30),
        swap: Some(record_at(6, -10, 12, 40)),
        ..Fake::with_pane()
    };
    let msg = "hit your limit";
    assert_eq!(
        run_with(&limit_input("s", msg), &mut d),
        Outcome::ResumedKeys
    );
    d.restart_at(START + 60);
    assert_eq!(run_with(&limit_input("s", msg), &mut d), Outcome::Duplicate);
    assert!(d.notes.is_empty(), "notes: {:?}", d.notes);
}

#[test]
fn a_run_that_waits_and_then_meets_a_duplicate_hands_on_once() {
    // Another hook claims the event during the wait: this run hands the
    // stop on after arming and ends as a duplicate at the commit, with no
    // second hand-off.
    let event = event_key("s", Some("rate_limit"), None, Some(STOP), Some("work"));
    let mut d = on_home().then(Act::ClaimThenSwap(event, fresh(1)));
    let out = run_with(&limit_input("s", STOP), &mut d);
    assert_eq!(out, Outcome::Duplicate);
    assert_eq!(d.notes.len(), 1, "notes: {:?}", d.notes);
    assert_eq!(d.arms, 1);
    assert_eq!(d.key_attempts, 0);
}

/// A print-mode session that stopped on `work`, after which a swap to
/// `spare`, noted before the hook started, made `spare` live. The guard
/// cannot read the session's last resume.
fn print_mode_on_outgoing_with_guard_fault() -> Fake {
    let mut d = Fake {
        cycle: Some(ledger("spare")),
        stop: Some(START - 300),
        swap: Some(record_at(1, -60, 12, 40)),
        ..print_mode()
    };
    d.guard.fail_resumes = true;
    d
}

#[test]
fn a_guard_fault_does_not_hide_a_print_mode_stop_on_the_outgoing_login() {
    // The print-mode hand-off runs before a failed guard read is acted on.
    // With a stop time the outgoing-login rule needs no past resume, so
    // the stop is still keyed on `work` and nothing is written against
    // `spare`, the login the rotator moved to. A hand-off that would fail
    // shows that none is even tried.
    let mut d = Fake {
        note_fails: Some(NOTE_NOT_STARTED),
        ..print_mode_on_outgoing_with_guard_fault()
    };
    let out = run_with(&limit_input("s", STOP), &mut d);
    // Issue #3994: the line names the unmet condition.
    assert_limit_ended_at_once_with(out, &d, amplihack_hooks::limit_resume::OUTGOING_LOGIN);
    assert!(d.notes.is_empty(), "notes: {:?}", d.notes);
    assert!(
        !d.guard.order.iter().any(|o| o == "note"),
        "no hand-off tried"
    );
    let outgoing = event_key("s", Some("rate_limit"), None, Some(STOP), Some("work"));
    assert!(
        outgoing.starts_with(&d.last_log().event),
        "the event is keyed on the outgoing login"
    );
}

#[test]
fn a_guard_fault_keeps_the_outgoing_key_when_the_session_waits() {
    // The same stop in a session that waits ends as `guard-failed`, as
    // before, and its line names the event by the outgoing login too.
    let mut d = Fake {
        interactive: true,
        ..print_mode_on_outgoing_with_guard_fault()
    };
    let out = run_with(&limit_input("s", STOP), &mut d);
    assert_eq!(out, Outcome::GuardFailed);
    assert!(d.notes.is_empty(), "notes: {:?}", d.notes);
    assert_ended_without_waiting(&d);
    let outgoing = event_key("s", Some("rate_limit"), None, Some(STOP), Some("work"));
    assert!(outgoing.starts_with(&d.last_log().event));
}

#[test]
fn a_guard_fault_still_hands_on_a_print_mode_stop_on_the_live_login() {
    // No swap after the stop: the session stopped on the live login, and
    // the rule needs nothing the failed read would have given.
    // Issue #3977: the run ends as `guard-failed` before its wait and
    // still hands the stop on.
    let mut d = print_mode();
    d.guard.fail_resumes = true;
    let out = run_with(&limit_input("s", STOP), &mut d);
    assert_eq!(out, Outcome::GuardFailed);
    assert_ended_without_waiting(&d);
    assert_eq!(d.notes, [("work".to_string(), stop_text(Some(STOP), None))]);
}
