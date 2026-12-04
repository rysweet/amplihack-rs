//! Issue #3568: which run of the accepted-call check shows a call accepted
//! (`usage_cmd::accepted`). Issue #3627: which shows a spend limit, with
//! the reset it states. The runs are written by the test; no `claude`
//! starts. Each case asserts the answer only.

use super::{Attempt, CallAnswer, Ended, ErrorReason, Raw, accepted};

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
fn a_spend_limit_message_after_the_deadline_is_declined() {
    let notice =
        "You've hit your org's monthly spend limit \u{b7} run /usage-credits to raise it\n";
    let got = accepted(&run(Ended::Deadline, false, notice, ""), NOW);
    assert_eq!(got, CallAnswer::Declined);
}

#[test]
fn a_failed_exit_an_empty_answer_or_an_unfinished_run_is_declined() {
    let declined = |a: &Attempt| accepted(a, NOW) == CallAnswer::Declined;
    assert!(declined(&run(Ended::Exited, false, "ok\n", "")));
    assert!(declined(&run(Ended::Exited, true, "  \n", "")));
    assert!(declined(&run(Ended::Deadline, false, "ok\n", "")));
    assert!(declined(&run(Ended::Cancelled, false, "ok\n", "")));
    let start = Ended::Failed(ErrorReason::StartFailed);
    assert!(declined(&run(start, false, "", "")));
    let none = Attempt {
        ended: Ended::Exited,
        output: None,
        success: true,
    };
    assert!(declined(&none));
}
