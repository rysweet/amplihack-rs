//! Issue #3977, part 4: a print-mode session that no step supervisor runs,
//! stopped by a spend-limit 429 on the live login of a `~/.claude`
//! session, ended at once with `watch-lost` and `not-interactive` after
//! handing the stop to the rotator. Nothing ran it again on the next login:
//! `auto_switch/rerun.rs` only wraps attempts `maybe_supervise` started.
//!
//! Now such a session hands the stop on, waits in the existing wait for a
//! swap record `judge_model_at` accepts, and is woken by exit 2 with
//! `RESUME_MSG`, never by keys. The wait ends on the move, the session's
//! exit, a prompt or `MAX_WAIT`; nothing in it is timed by the hook. A
//! supervised attempt and a print-mode stop the rotator is not handed end
//! at once, as before. Uses the event-scripted fake.
use super::*;
use amplihack_hooks::limit_resume::decide::stop_text;
use amplihack_hooks::limit_resume::move_resume::NOT_INTERACTIVE;

const STOP: &str = "API Error: 429 You have reached your specified API usage limits.";

/// An unsupervised print-mode session on `~/.claude`, with a pane named
/// in its environment (a `claude -p` started inside a tmux step), which
/// stopped a moment before the hook started on the live login `work`.
fn print_on_home() -> Fake {
    Fake {
        interactive: false,
        supervised: false,
        home_session: true,
        stop: Some(START - 5),
        ..Fake::with_pane()
    }
}

/// A change made to the print-mode session before it runs.
type Shape = fn(Fake) -> Fake;

fn handed_on_once(d: &Fake) {
    assert_eq!(
        d.notes,
        [("work".to_string(), stop_text(Some(STOP), None))],
        "the stop is handed on once, for the live login"
    );
}

#[test]
fn a_print_mode_spend_limit_stop_waits_for_the_move_and_wakes_by_exit_2() {
    let mut d = print_on_home().then(Act::Swap(fresh(1)));
    let out = run_with(&limit_input("s", STOP), &mut d);
    assert_eq!(out, Outcome::NotResumed);
    assert_eq!(out.exit_code(), 2, "the session is woken");
    handed_on_once(&d);
    assert_eq!(d.arms, 1);
    assert_eq!(d.waits, [DEADLINE], "one wait, to the existing deadline");
    let order: Vec<&str> = d.guard.order.iter().map(String::as_str).collect();
    let at = |s: &str| order.iter().position(|o| *o == s).unwrap();
    assert!(at("arm") < at("note"), "handed on after arming: {order:?}");
    assert!(at("note") < at("wait"), "and before the wait: {order:?}");
    assert_eq!(d.pane_calls, 0, "no pane is looked at");
    assert_eq!(d.screen_calls, 0);
    assert_eq!(d.key_attempts, 0, "print mode has no screen to type into");
    assert!(d.guard_is_empty(), "a wake records nothing");
    let last = d.last_log();
    assert_eq!(last.detail.as_deref(), Some(NOT_INTERACTIVE));
    assert_eq!(last.swap_seq, Some(1));
}

#[test]
fn the_wait_ends_only_on_a_swap_record_that_resumes() {
    // A rewrite of the record seen at the start, a swap from before the
    // stop and a swap onto a full login each leave the session waiting.
    let mut d = Fake {
        swap: Some(old(1)),
        ..print_on_home()
    }
    .then(Act::Touch)
    .then(Act::Swap(old(2)))
    .then(Act::Swap(record_at(3, 600, 100, 40)))
    .then(Act::Swap(fresh(4)));
    let out = run_with(&limit_input("s", STOP), &mut d);
    assert_eq!(out, Outcome::NotResumed);
    assert_eq!(d.waits.len(), 4, "woken by the fourth swap event only");
    assert_eq!(d.last_log().swap_seq, Some(4));
    assert_eq!(
        d.outcomes(),
        [Outcome::SwapStale, Outcome::SwapNoRoom, Outcome::NotResumed]
    );
    assert_eq!(d.key_attempts, 0);
    handed_on_once(&d);
}

#[test]
fn the_rotators_move_on_the_handed_on_stop_releases_the_wait() {
    // The stand-in rotator moves at once on the recorded block: the swap
    // it writes is the next event, with nothing else scripted.
    let mut d = Fake {
        swap_on_note: Some(fresh(1)),
        ..print_on_home()
    };
    let out = run_with(&limit_input("s", STOP), &mut d);
    assert_eq!(out, Outcome::NotResumed);
    assert_eq!(out.exit_code(), 2);
    assert_eq!(d.waits.len(), 1);
    handed_on_once(&d);
}

#[test]
fn with_no_move_the_wait_ends_at_the_existing_deadline_without_a_wake() {
    let mut d = print_on_home();
    let out = run_with(&limit_input("s", STOP), &mut d);
    assert_eq!(out, Outcome::NoCapacityTimeout);
    assert_eq!(out.exit_code(), 0);
    assert_eq!(d.waits, [DEADLINE]);
    handed_on_once(&d);
}

#[test]
fn a_session_that_exits_while_it_waits_ends_the_wait() {
    let mut d = print_on_home().then(Act::SessionGone);
    let out = run_with(&limit_input("s", STOP), &mut d);
    assert_eq!(out, Outcome::SessionGone);
    assert_eq!(out.exit_code(), 0);
    handed_on_once(&d);
}

#[test]
fn a_print_mode_run_that_ends_before_its_wait_still_hands_the_stop_on() {
    let mut down = Fake {
        rotator_down: true,
        ..print_on_home()
    };
    assert_eq!(
        run_with(&limit_input("s", STOP), &mut down),
        Outcome::RotatorDown
    );
    handed_on_once(&down);
    assert_eq!(down.arms, 0);

    let mut lost = Fake {
        arm_err: true,
        ..print_on_home()
    };
    assert_eq!(
        run_with(&limit_input("s", STOP), &mut lost),
        Outcome::WatchLost
    );
    handed_on_once(&lost);
    assert!(lost.waits.is_empty());
}

#[test]
fn print_mode_stops_the_rotator_is_not_handed_still_end_at_once() {
    // Issue #3994: a stop on `~/.claude` that fails the hand-off rule names
    // the unmet condition; the others keep `not-interactive`.
    let cases: [(&str, Shape, &str); 3] = [
        (
            "supervised attempt",
            |d| Fake {
                supervised: true,
                ..d
            },
            NOT_INTERACTIVE,
        ),
        (
            "not on ~/.claude",
            |d| Fake {
                home_session: false,
                ..d
            },
            NOT_INTERACTIVE,
        ),
        (
            "no stop time",
            |d| Fake { stop: None, ..d },
            amplihack_hooks::limit_resume::NO_STOP_TIME,
        ),
    ];
    for (name, shape, detail) in cases {
        let mut d = shape(print_on_home()).then(Act::Swap(fresh(1)));
        let out = run_with(&limit_input("s", STOP), &mut d);
        assert_eq!(out, Outcome::WatchLost, "{name}");
        assert_eq!(d.arms, 0, "{name}: nothing armed");
        assert!(d.waits.is_empty(), "{name}: no wait");
        assert!(d.notes.is_empty(), "{name}: {:?}", d.notes);
        assert_eq!(d.last_log().detail.as_deref(), Some(detail), "{name}");
    }
}

#[test]
fn an_interactive_session_still_resumes_by_keys() {
    let mut d = Fake {
        interactive: true,
        ..print_on_home()
    }
    .then(Act::Swap(fresh(1)));
    let out = run_with(&limit_input("s", STOP), &mut d);
    assert_eq!(out, Outcome::ResumedKeys);
    assert!(d.key_attempts > 0);
}
