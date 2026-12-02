//! Issue #3568: which run of the accepted-call check shows a call accepted
//! (`usage_cmd::accepted`). The runs are written by the test; no `claude`
//! starts. Each case asserts the boolean only.

use super::{Attempt, Ended, ErrorReason, Raw, accepted};

const NOW: i64 = 1_800_000_000;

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
    assert!(accepted(&run(Ended::Exited, true, "ok\n", ""), NOW));
}

#[test]
fn a_weekly_limit_message_is_not_accepted_whatever_the_status() {
    let notice = "You've hit your weekly limit \u{b7} resets Dec 5, 11pm (UTC)\n";
    for success in [true, false] {
        assert!(!accepted(&run(Ended::Exited, success, notice, ""), NOW));
        assert!(!accepted(&run(Ended::Exited, success, "", notice), NOW));
    }
}

#[test]
fn a_failed_exit_an_empty_answer_or_an_unfinished_run_is_not_accepted() {
    assert!(!accepted(&run(Ended::Exited, false, "ok\n", ""), NOW));
    assert!(!accepted(&run(Ended::Exited, true, "  \n", ""), NOW));
    assert!(!accepted(&run(Ended::Deadline, false, "ok\n", ""), NOW));
    assert!(!accepted(&run(Ended::Cancelled, false, "ok\n", ""), NOW));
    let start = Ended::Failed(ErrorReason::StartFailed);
    assert!(!accepted(&run(start, false, "", ""), NOW));
    let none = Attempt {
        ended: Ended::Exited,
        output: None,
        success: true,
    };
    assert!(!accepted(&none, NOW));
}
