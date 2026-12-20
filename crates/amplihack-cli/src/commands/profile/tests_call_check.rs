//! Issue #3568: which run of the accepted-call check shows a call accepted
//! (`usage_cmd::accepted`). Issue #3627: which shows a spend limit, with
//! the reset it states, and which got no answer from the login, with the
//! cause. The runs are written by the test; no `claude` starts. Each case
//! asserts the answer only.

use super::{Attempt, CallAnswer, CallFault, CallReply, Ended, ErrorReason, Raw, accepted, reply};

const NOW: i64 = 1_800_000_000;

#[test]
fn probe_attempts_mark_only_the_child_as_non_session() {
    use crate::commands::profile::probe_sandbox::PROBE_CHILD_ENV;
    use std::process::Command;
    use std::time::{Duration, Instant};

    let before = std::env::var_os(PROBE_CHILD_ENV);
    for input in [None, Some(b"control request\n".as_slice())] {
        let mut cmd = Command::new("sh");
        cmd.env_remove(PROBE_CHILD_ENV);
        cmd.args([
            "-c",
            "cat >/dev/null; test \"$AMPLIHACK_PROFILE_PROBE_CHILD\" = 1",
        ]);
        let a = super::attempt(cmd, input, Instant::now() + Duration::from_secs(20));
        assert!(a.success);
        assert!(matches!(a.ended, Ended::Exited));
    }
    assert_eq!(std::env::var_os(PROBE_CHILD_ENV), before);
}

fn run(ended: Ended, success: bool, stdout: &str, stderr: &str) -> Attempt {
    Attempt {
        ended,
        output: Some(Raw {
            stdout: stdout.to_string(),
            stderr: stderr.to_string(),
        }),
        success,
    }
}

#[test]
fn a_clean_answer_with_status_zero_is_accepted() {
    let got = accepted(&run(Ended::Exited, true, "ok\n", ""), NOW);
    assert_eq!(got, CallAnswer::Accepted);
}

#[test]
fn a_weekly_limit_message_is_declined_whatever_the_status() {
    let notice = "You've hit your weekly limit \u{b7} resets Dec 5, 11pm (UTC)\n";
    for success in [true, false] {
        let out = accepted(&run(Ended::Exited, success, notice, ""), NOW);
        let err = accepted(&run(Ended::Exited, success, "", notice), NOW);
        assert_eq!(out, CallAnswer::Declined);
        assert_eq!(err, CallAnswer::Declined);
    }
}

#[test]
fn a_spend_limit_message_is_a_spend_limit_whatever_the_status() {
    let notice =
        "You've hit your org's monthly spend limit \u{b7} run /usage-credits to raise it\n";
    for success in [true, false] {
        for (stdout, stderr) in [(notice, ""), ("", notice)] {
            let got = accepted(&run(Ended::Exited, success, stdout, stderr), NOW);
            assert!(
                matches!(got, CallAnswer::SpendLimit { .. }),
                "success {success}: {got:?}"
            );
        }
    }
}

#[test]
fn a_spend_limit_message_after_the_deadline_is_no_answer() {
    let notice =
        "You've hit your org's monthly spend limit \u{b7} run /usage-credits to raise it\n";
    let got = accepted(&run(Ended::Deadline, false, notice, ""), NOW);
    assert_eq!(got, CallAnswer::Unanswered(CallFault::Deadline));
}

#[test]
fn a_failed_exit_or_an_empty_answer_is_declined() {
    let declined = |a: &Attempt| accepted(a, NOW) == CallAnswer::Declined;
    assert!(declined(&run(Ended::Exited, false, "ok\n", "")));
    assert!(declined(&run(Ended::Exited, true, "  \n", "")));
}

/// Issue #3627: a run that did not end on its own, or whose output was not
/// read, is no answer from the login, and says why.
#[test]
fn an_unfinished_or_unread_run_is_no_answer_with_its_cause() {
    let got = |ended: Ended| accepted(&run(ended, false, "ok\n", ""), NOW);
    assert_eq!(
        got(Ended::Deadline),
        CallAnswer::Unanswered(CallFault::Deadline)
    );
    assert_eq!(
        got(Ended::Cancelled),
        CallAnswer::Unanswered(CallFault::Cancelled)
    );
    for (reason, fault) in [
        (ErrorReason::StartFailed, CallFault::StartFailed),
        (ErrorReason::ReadFailed, CallFault::ReadFailed),
        (ErrorReason::WaitFailed, CallFault::WaitFailed),
        (ErrorReason::NoClaude, CallFault::NoClaude),
        (ErrorReason::ProfileRefused, CallFault::ProfileRefused),
    ] {
        assert_eq!(
            got(Ended::Failed(reason)),
            CallAnswer::Unanswered(fault),
            "{reason:?}"
        );
    }
    let none = Attempt {
        ended: Ended::Exited,
        output: None,
        success: true,
    };
    assert_eq!(
        accepted(&none, NOW),
        CallAnswer::Unanswered(CallFault::ReadFailed)
    );
}

/// Each cause has its own words, so a line tells the causes apart. The test
/// checks only that they differ, not what they say (issue #3627).
#[test]
fn each_cause_has_its_own_fixed_words() {
    let all = [
        CallFault::NoClaude,
        CallFault::ProfileRefused,
        CallFault::StartFailed,
        CallFault::ReadFailed,
        CallFault::WaitFailed,
        CallFault::Deadline,
        CallFault::Cancelled,
        CallFault::NoHomeKey,
    ];
    let words: std::collections::BTreeSet<&str> = all.iter().map(|f| f.as_str()).collect();
    assert_eq!(words.len(), all.len(), "{words:?}");
}

/// Issue #3854: a call not started because the login's refresh token is
/// past its limit has words of its own, apart from every other cause.
#[test]
fn a_call_not_started_for_an_ended_refresh_token_has_its_own_words() {
    let others = [
        CallFault::NoClaude,
        CallFault::ProfileRefused,
        CallFault::StartFailed,
        CallFault::ReadFailed,
        CallFault::WaitFailed,
        CallFault::Deadline,
        CallFault::Cancelled,
        CallFault::NoHomeKey,
    ];
    let words = CallFault::RefreshEnded.as_str();
    assert!(!words.is_empty());
    assert!(others.iter().all(|f| f.as_str() != words), "{words}");
}

// --- Issue #3818: the reply the entry call before a move reads -------------------------

/// A limit message of any kind is a limit, told apart from a spend limit,
/// whatever the exit status; its fold is what `accepted` gives.
#[test]
fn any_limit_message_is_a_limit_and_folds_as_before() {
    let weekly = "You've hit your weekly limit \u{b7} resets Dec 5, 11pm (UTC)\n";
    let spend = "You've hit your org's monthly spend limit \u{b7} run /usage-credits to raise it\n";
    for success in [true, false] {
        let a = run(Ended::Exited, success, weekly, "");
        assert!(matches!(
            reply(&a, NOW),
            CallReply::Limit { spend: false, .. }
        ));
        assert_eq!(CallAnswer::from(reply(&a, NOW)), accepted(&a, NOW));
        let a = run(Ended::Exited, success, "", spend);
        assert!(matches!(
            reply(&a, NOW),
            CallReply::Limit { spend: true, .. }
        ));
        assert_eq!(CallAnswer::from(reply(&a, NOW)), accepted(&a, NOW));
    }
}

/// A failed exit or an empty answer with no limit message is `Failed`, and
/// folds to a declined call; a clean answer and a run with no answer fold to
/// what they were.
#[test]
fn a_failed_exit_or_an_empty_answer_is_failed_and_folds_to_declined() {
    for a in [
        run(Ended::Exited, false, "ok\n", ""),
        run(Ended::Exited, true, "  \n", ""),
    ] {
        assert_eq!(reply(&a, NOW), CallReply::Failed);
        assert_eq!(CallAnswer::from(reply(&a, NOW)), CallAnswer::Declined);
    }
    let ok = run(Ended::Exited, true, "ok\n", "");
    assert_eq!(reply(&ok, NOW), CallReply::Accepted);
    let late = run(Ended::Deadline, false, "ok\n", "");
    assert_eq!(
        reply(&late, NOW),
        CallReply::Unanswered(CallFault::Deadline)
    );
    assert_eq!(CallAnswer::from(reply(&late, NOW)), accepted(&late, NOW));
}
