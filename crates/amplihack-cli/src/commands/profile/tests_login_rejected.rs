//! Issue #1621: `Output::login_rejected`, the rejected-login trigger of
//! harness overflow.
//!
//! A step whose output reads as a rejected login is run again from the start
//! on another harness, so the reading must not take the model's own words
//! for the harness's. It reads the same position a usage-limit message is
//! read at: a line of stderr, or the last non-empty line of the stdout tail,
//! and only a line in the harness's own shape.
//!
//! Wired from `attempt.rs` with `#[cfg(test)] mod tests_login_rejected;`.

use super::Output;

fn failed(stderr: &str, stdout: &str) -> Output {
    Output {
        failed: true,
        stderr: stderr.as_bytes().to_vec(),
        stdout: stdout.as_bytes().to_vec(),
    }
}

#[test]
fn the_harness_s_own_line_on_stderr_is_a_rejected_login() {
    for line in [
        "Not logged in · Please run /login",
        "Invalid API key · Please run /login",
        "OAuth token has expired. Run /login to sign in again.",
        "Login required",
        "ERROR: Not logged in",
        "API Error: 401 {\"type\":\"error\",\"error\":{\"type\":\"authentication_error\",\"message\":\"OAuth token has expired.\"}} · Please run /login",
    ] {
        let text = format!("amplihack: starting\n{line}\n");
        assert!(failed(&text, "").login_rejected(), "{line}");
    }
}

#[test]
fn the_harness_s_own_line_closing_stdout_is_a_rejected_login() {
    for line in [
        "Not logged in · Please run /login",
        "Error: Invalid API key · Please run /login",
        "Invalid API key · Fix external API key",
    ] {
        let out = format!("{line}\n\n");
        assert!(failed("", &out).login_rejected(), "{line}");
    }
}

#[test]
fn a_model_answer_that_mentions_a_login_is_not_a_rejected_login() {
    // A step that worked on login code, then failed for its own reasons.
    let answers = [
        "I changed the handler so a user who is not logged in is sent to /login.\n\
         The tests still fail: 3 of 40.\n",
        "The fix checks for authentication_error before retrying.\nDone.\n",
        // The model quotes the harness's own line part way through its answer.
        "The CLI printed:\nNot logged in · Please run /login\nso I added a check for it.\n",
        // The phrase goes on in words.
        "Not logged in users are redirected to the sign-in page\n",
        // An instruction that ends with the command, without Claude's form.
        "If this happens again, run /login\n",
    ];
    for answer in answers {
        assert!(!failed("", answer).login_rejected(), "{answer}");
        assert!(
            !failed("Error: 3 tests failed\n", answer).login_rejected(),
            "{answer}"
        );
    }
}

#[test]
fn a_stderr_sentence_that_mentions_a_login_is_not_a_rejected_login() {
    let err = "amplihack: profile b is not logged in, keeping profile a\n";
    assert!(!failed(err, "attempt 1 output\n").login_rejected());
}

#[test]
fn an_attempt_that_did_not_fail_is_never_a_rejected_login() {
    let out = Output {
        failed: false,
        stderr: b"Not logged in \xc2\xb7 Please run /login\n".to_vec(),
        stdout: Vec::new(),
    };
    assert!(!out.login_rejected());
}
