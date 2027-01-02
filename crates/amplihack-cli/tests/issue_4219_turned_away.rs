//! A launch that was turned away ends with exit status 83 and writes one
//! `amplihack.launch.turned_away` line on stderr. A turn that ran and failed
//! keeps its own status and writes no such line.
//!
//! The real `amplihack` binary runs against stand-in client programs; see
//! `issue_1618_fixture`, whose clock is `TEST_NOW`.

#![cfg(unix)]

use crate::issue_1618_fixture::{
    Fixture, LIMIT_TEXT, REJECTED_429, SPEND_TEXT, SUBSCRIPTION_429, WEEKLY_TEXT, claude_stdout,
    describe, executable, private_file, text, wait_lines,
};
use crate::issue_1618_wait_profiles::{switch_on, with_profiles};
use std::process::Output;

const PREFIX: &str = "amplihack.launch.turned_away ";
const STATUS: i32 = 83;
const NOT_LOGGED_IN: &str = "Not logged in · Please run /login";
const RATE_429: &str = r#"API Error: 429 {"type":"error","error":{"type":"rate_limit_error","message":"This request would exceed your account's rate limit."}}"#;

/// The reason lines on stderr, prefix removed.
fn reasons(out: &Output) -> Vec<String> {
    text(&out.stderr)
        .lines()
        .filter_map(|l| l.strip_prefix(PREFIX))
        .map(str::to_string)
        .collect()
}

/// A recipe step whose first attempt prints `message` on stderr and exits
/// `exit`, with the wait `wait`.
fn step(f: &Fixture, message: &str, wait: &str, exit: &str) -> Output {
    let mut c = f.step();
    c.env("AMPLIHACK_USAGE_LIMIT_WAIT", wait)
        .env("LIMIT_MESSAGE", message)
        .env("LIMIT_EXIT", exit);
    f.run(&mut c)
}

fn assert_turned_away(f: &Fixture, out: &Output, reason: &str) {
    assert_eq!(out.status.code(), Some(STATUS), "{}", describe(out));
    assert_eq!(reasons(out), vec![reason], "{}", describe(out));
    assert_eq!(f.count("0"), 1, "one launch: {}", describe(out));
}

/// The turn's own status `code`, and no reason line.
fn assert_own_status(f: &Fixture, out: &Output, code: i32) {
    assert_eq!(out.status.code(), Some(code), "{}", describe(out));
    assert!(reasons(out).is_empty(), "{}", describe(out));
    assert_eq!(f.count("0"), 1, "one launch: {}", describe(out));
}

#[test]
fn each_limit_sentence_with_the_wait_off_is_turned_away() {
    // The sentence, the reason line's `kind=`, and its `reset=`, empty when
    // the sentence states none.
    let cases: &[(&str, &str, &str)] = &[
        (LIMIT_TEXT, "session", "2026-10-18T15:30:00Z"),
        (
            "You've hit your 5-hour limit · resets 8:30am (America/Los_Angeles)",
            "session",
            "2026-10-18T15:30:00Z",
        ),
        // "Oct 8" is past on the fixture's clock, so it is next year's.
        (WEEKLY_TEXT, "weekly", "2027-10-08T07:00:00Z"),
        (
            "You've hit your Opus limit · resets 8:30am (America/Los_Angeles)",
            "session",
            "2026-10-18T15:30:00Z",
        ),
        (
            "You've hit your Sonnet limit · resets 8:30am (America/Los_Angeles)",
            "session",
            "2026-10-18T15:30:00Z",
        ),
        (
            "You've hit your Fable limit · resets 8:30am (America/Los_Angeles)",
            "session",
            "2026-10-18T15:30:00Z",
        ),
        (SPEND_TEXT, "spend", ""),
        (
            "Your workspace is out of credits. Add credits to continue.",
            "credits",
            "",
        ),
        (
            "usage limit reached. You've reached your usage limit",
            "session",
            "",
        ),
        ("You've hit your usage limit.", "session", ""),
        (
            "service rate limit; retry later or check account quota",
            "session",
            "",
        ),
        (
            "Gemini usage limit (session): quota exceeded · resets 2026-10-18T15:30:00Z",
            "session",
            "2026-10-18T15:30:00Z",
        ),
        (
            "agy usage limit (weekly): quota exhausted · resets 2026-10-20T00:00:00Z",
            "weekly",
            "2026-10-20T00:00:00Z",
        ),
    ];
    for &(sentence, kind, reset) in cases {
        let f = Fixture::new();
        let out = step(&f, sentence, "0", "1");
        assert_eq!(
            out.status.code(),
            Some(STATUS),
            "{sentence}: {}",
            describe(&out)
        );
        assert_eq!(f.count("0"), 1, "{sentence}: {}", describe(&out));
        let lines = reasons(&out);
        assert_eq!(lines.len(), 1, "{sentence}: {}", describe(&out));
        let head = format!("reason=usage_limit kind={kind}");
        match reset {
            "" => assert_eq!(lines[0], head, "{sentence}"),
            at => assert_eq!(lines[0], format!("{head} reset={at}"), "{sentence}"),
        }
        assert_eq!(
            wait_lines(&out),
            vec!["skipped reason=disabled"],
            "{sentence}"
        );
        assert!(
            text(&out.stderr).lines().any(|l| l == sentence),
            "{}",
            describe(&out)
        );
        assert_eq!(claude_stdout(&out), "attempt 1 output\n", "{sentence}");
    }
}

#[test]
fn a_limit_is_turned_away_whatever_status_the_client_gave() {
    let f = Fixture::new();
    let out = step(&f, LIMIT_TEXT, "0", "7");
    assert_turned_away(
        &f,
        &out,
        "reason=usage_limit kind=session reset=2026-10-18T15:30:00Z",
    );
}

#[test]
fn a_missing_program_is_turned_away_once_from_a_supervised_step() {
    let f = Fixture::new();
    let mut c = f.step();
    c.env("AMPLIHACK_CLAUDE_BINARY_PATH", f.root.join("absent"));
    let out = f.run(&mut c);
    assert_eq!(out.status.code(), Some(STATUS), "{}", describe(&out));
    assert_eq!(reasons(&out), vec!["reason=program_unavailable"]);
    assert_eq!(f.count("0"), 0);
}

#[test]
fn a_missing_program_is_turned_away_for_another_program() {
    let f = Fixture::new();
    let mut c = f.cmd(&["copilot", "--subprocess-safe", "--", "-p", "step"]);
    c.env("AMPLIHACK_COPILOT_BINARY_PATH", f.root.join("absent"))
        .env("COPILOT_BINARY_PATH", f.root.join("absent"));
    let out = f.run(&mut c);
    assert_eq!(out.status.code(), Some(STATUS), "{}", describe(&out));
    assert_eq!(reasons(&out), vec!["reason=program_unavailable"]);
    assert!(text(&out.stderr).contains("error: "), "{}", describe(&out));
}

#[test]
fn a_missing_codex_is_turned_away() {
    let f = Fixture::new();
    let mut c = f.cmd(&["codex", "--", "exec", "-"]);
    c.env("AMPLIHACK_CODEX_BINARY_PATH", f.root.join("absent"))
        .env("CODEX_BINARY_PATH", f.root.join("absent"));
    let out = f.run(&mut c);
    assert_eq!(out.status.code(), Some(STATUS), "{}", describe(&out));
    assert_eq!(reasons(&out), vec!["reason=program_unavailable"]);
}

#[test]
fn missing_claude_after_a_profile_switch_is_a_launch_failure() {
    let f = with_profiles();
    switch_on(&f);
    let stub = f.tools.join("claude");
    executable(
        &stub,
        r#"#!/bin/sh
case "$1" in --version) echo '2.1.319 (Claude Code)'; exit 0 ;; esac
/bin/rm "$0" || exit 9
printf '%s\n' "$LIMIT_MESSAGE" >&2
exit 7
"#,
    );
    let mut c = f.step();
    c.env("AMPLIHACK_USAGE_LIMIT_WAIT", "0")
        .env("PATH", &f.tools)
        .env("CLAUDE_CONFIG_DIR", f.profiles.join("X"))
        .env("AMPLIHACK_CLAUDE_PROFILE", "X");
    let out = c.output().unwrap();
    assert!(!stub.exists(), "{}", describe(&out));
    assert!(
        text(&out.stderr).contains(stub.to_str().unwrap()),
        "{}",
        describe(&out)
    );
    assert_eq!(out.status.code(), Some(1), "{}", describe(&out));
    assert!(!text(&out.stderr).contains(PREFIX), "{}", describe(&out));
}

#[test]
fn missing_gemini_after_a_short_stop_is_a_launch_failure() {
    let f = Fixture::new();
    let stub = f.tools.join("gemini");
    executable(
        &stub,
        r#"#!/bin/sh
case "$1" in --version) echo 0.74.0; exit 0 ;; esac
/bin/rm "$0" || exit 9
printf '%s\n' "$STOP" >&2
exit 173
"#,
    );
    let mut c = f.cmd(&["gemini", "--subprocess-safe", "--", "-p", "step"]);
    c.env("PATH", &f.tools)
        .env("AMPLIHACK_GEMINI_BINARY_PATH", &stub)
        .env("AMPLIHACK_RATELIMIT_RETRIES_TAKEN_OVER", "1")
        .env("AMPLIHACK_RATELIMIT_MAX_RETRIES", "0")
        .env("AMPLIHACK_RATELIMIT_BASE_DELAY_SECS", "0")
        .env(
            "STOP",
            crate::issue_3819_gemini_short_stop_relaunch::capacity_shortage(),
        );
    let out = c.output().unwrap();
    assert!(!stub.exists(), "{}", describe(&out));
    assert!(
        text(&out.stderr).contains(stub.to_str().unwrap()),
        "{}",
        describe(&out)
    );
    assert_eq!(out.status.code(), Some(1), "{}", describe(&out));
    assert!(!text(&out.stderr).contains(PREFIX), "{}", describe(&out));

    // A new step with the same missing program has never run a client.
    let out = c.output().unwrap();
    assert_eq!(out.status.code(), Some(STATUS), "{}", describe(&out));
    assert_eq!(reasons(&out), vec!["reason=program_unavailable"]);
}

#[test]
fn a_rejected_sign_in_is_turned_away_with_the_wait_on_and_off() {
    for wait in ["1", "0"] {
        let f = Fixture::new();
        let out = step(&f, NOT_LOGGED_IN, wait, "1");
        assert_turned_away(&f, &out, "reason=sign_in_rejected");
    }
}

#[test]
fn a_rate_limit_is_turned_away_only_with_the_wait_off() {
    let f = Fixture::new();
    let out = step(&f, RATE_429, "0", "1");
    assert_turned_away(&f, &out, "reason=rate_limit");

    let f = Fixture::new();
    let out = step(&f, RATE_429, "1", "1");
    assert_own_status(&f, &out, 1);
}

fn check_client_429(line: &str) {
    let f = Fixture::new();
    let mut c = f.step();
    c.env("AMPLIHACK_USAGE_LIMIT_WAIT", "0")
        .env("LIMIT_MESSAGE", "")
        .env("STDOUT_TEXT", format!("{line}\n\n"));
    assert_turned_away(&f, &f.run(&mut c), "reason=rate_limit");

    let f = Fixture::new();
    let diagnostic = format!("warning\n{line}\nclosing");
    assert_turned_away(&f, &step(&f, &diagnostic, "0", "1"), "reason=rate_limit");

    let f = Fixture::new();
    let out = step(&f, line, "1", "1");
    assert_own_status(&f, &out, 1);
    assert!(wait_lines(&out).is_empty(), "{}", describe(&out));
}

#[test]
fn client_429_request_rejected() {
    check_client_429(REJECTED_429);
}

#[test]
fn client_429_subscription() {
    check_client_429(SUBSCRIPTION_429);
}

fn auto_switch_step(f: &Fixture, message: &str, answer: &str) -> Output {
    switch_on(f);
    let mut c = f.step();
    c.env("AMPLIHACK_USAGE_LIMIT_WAIT", "0")
        .env("AMPLIHACK_CLAUDE_PROFILE", "X")
        .env("CLAUDE_CONFIG_DIR", f.profiles.join("X"))
        .env("LIMIT_MESSAGE", message)
        .env("STDOUT_TEXT", answer);
    f.run(&mut c)
}

#[test]
fn client_429_neither_marks_the_login_full_nor_moves_the_step() {
    let f = with_profiles();
    let out = auto_switch_step(&f, SUBSCRIPTION_429, "");
    assert!(
        !f.profiles.join(".auto-switch.d/usage.json").exists(),
        "the login was marked full: {}",
        describe(&out)
    );
    assert_eq!(
        f.call("0", 1)["PROFILE"],
        "X",
        "the step moved to another login: {}",
        describe(&out)
    );
    assert_turned_away(&f, &out, "reason=rate_limit");
}

#[test]
fn client_429_in_the_middle_of_an_answer_keeps_the_original_failure() {
    for line in [REJECTED_429, SUBSCRIPTION_429] {
        for answer in [
            format!("{line}\nThe task is unfinished."),
            format!("The log said {line}"),
        ] {
            let f = with_profiles();
            let out = auto_switch_step(&f, "", &answer);
            assert_own_status(&f, &out, 1);
        }
    }
}

#[test]
fn client_429_beside_a_real_usage_limit_still_moves_the_step() {
    let f = with_profiles();
    let out = auto_switch_step(&f, LIMIT_TEXT, SUBSCRIPTION_429);
    assert!(out.status.success(), "{}", describe(&out));
    assert_eq!(f.call("0", 2)["PROFILE"], "Y");
    assert!(f.profiles.join(".auto-switch.d/usage.json").is_file());
}

#[test]
fn a_turn_that_ran_and_failed_keeps_its_own_status() {
    for wait in ["1", "0"] {
        let f = Fixture::new();
        let out = step(&f, "error: the tests failed", wait, "7");
        assert_own_status(&f, &out, 7);
    }
}

/// A marker in the answer with no harness's limit sentence where one is read
/// is not a limit.
#[test]
fn an_answer_that_mentions_a_usage_limit_is_not_turned_away() {
    let f = Fixture::new();
    let mut c = f.step();
    c.env("AMPLIHACK_USAGE_LIMIT_WAIT", "0")
        .env("STDOUT_TEXT", format!("{LIMIT_TEXT}\nThen I stopped."))
        .env("LIMIT_MESSAGE", "error: the request was refused")
        .env("LIMIT_EXIT", "7");
    let out = f.run(&mut c);
    assert_own_status(&f, &out, 7);
}

/// Claude Code's result object under `--output-format json`, cut to the fields
/// that tell of a failed request. The message is in `result`, and the client
/// writes nothing on stderr.
fn json_result(status: u16, message: &str) -> String {
    serde_json::json!({
        "type": "result",
        "is_error": true,
        "api_error_status": status,
        "result": message,
    })
    .to_string()
}

/// A recipe step run with `--output-format json` whose client fails with
/// `result` on stdout, with the wait `wait`.
fn json_step(f: &Fixture, result: &str, wait: &str) -> Output {
    let mut c = f.cmd(&[
        "claude",
        "--subprocess-safe",
        "--",
        "-p",
        "step",
        "--output-format",
        "json",
    ]);
    c.env("AMPLIHACK_USAGE_LIMIT_WAIT", wait)
        .env("LIMIT_MESSAGE", "")
        .env("STDOUT_TEXT", result);
    f.run(&mut c)
}

/// The supervisor reads these messages as lines of text, so it does not see one
/// inside a JSON result: the launch keeps the client's status.
#[test]
fn a_message_inside_a_json_result_is_not_turned_away() {
    for (status, message) in [
        (429, REJECTED_429),
        (429, SUBSCRIPTION_429),
        (429, LIMIT_TEXT),
        (401, NOT_LOGGED_IN),
    ] {
        let f = Fixture::new();
        let result = json_result(status, message);
        let out = json_step(&f, &result, "0");
        assert_own_status(&f, &out, 1);
        assert_eq!(
            claude_stdout(&out),
            format!("attempt 1 output\n{result}\n"),
            "{}",
            describe(&out)
        );
    }

    // With the wait on, the limit starts no wait.
    let f = Fixture::new();
    let out = json_step(&f, &json_result(429, LIMIT_TEXT), "1");
    assert_own_status(&f, &out, 1);
    assert_eq!(wait_lines(&out), vec!["skipped reason=no_limit_message"]);
}

/// A failure of the work is the verdict, whatever refusal stands beside it. A
/// failure of the environment is the verdict beside a 429.
#[test]
fn a_work_failure_beside_a_refusal_keeps_its_own_status() {
    let work = "test result: FAILED. 3 passed; 1 failed";
    for (line, other, wait) in [
        (RATE_429, work, "0"),
        (RATE_429, "Error: permission denied", "0"),
        (NOT_LOGGED_IN, work, "0"),
        (NOT_LOGGED_IN, work, "1"),
    ] {
        let f = Fixture::new();
        let message = format!("{line}\n{other}");
        let out = step(&f, &message, wait, "7");
        assert_own_status(&f, &out, 7);
    }
}

/// A usage-limit line beside a failure of the work, or of the environment, is
/// not read as a limit.
#[test]
fn a_failure_beside_a_usage_limit_keeps_its_own_status() {
    for other in [
        "test result: FAILED. 3 passed; 1 failed",
        "Error: permission denied",
    ] {
        let f = Fixture::new();
        let out = step(&f, &format!("{LIMIT_TEXT}\n{other}"), "0", "7");
        assert_own_status(&f, &out, 7);
    }
}

/// An earlier failed test still rules out a wait when the limit comes last.
#[test]
fn a_usage_limit_after_a_work_failure_starts_no_wait() {
    let f = Fixture::new();
    let message = format!("test result: FAILED\n{LIMIT_TEXT}");
    let out = step(&f, &message, "1", "7");
    assert_own_status(&f, &out, 7);
    assert!(wait_lines(&out).is_empty(), "{}", describe(&out));
    assert_eq!(claude_stdout(&out), "attempt 1 output\n");
}

/// A client stopped by a signal was stopped, not turned away.
#[test]
fn a_client_killed_by_a_signal_keeps_its_signal_status() {
    for line in [LIMIT_TEXT, RATE_429, NOT_LOGGED_IN] {
        let f = Fixture::new();
        let stub = f.root.join("signalled");
        executable(
            &stub,
            "#!/bin/sh\ncase \"$1\" in --version) echo '2.1.319 (Claude Code)'; exit 0 ;; esac\n\
             printf '%s\\n' \"$LIMIT_MESSAGE\" >&2\nkill -TERM $$\n",
        );
        let mut c = f.step();
        c.env("AMPLIHACK_USAGE_LIMIT_WAIT", "0")
            .env("AMPLIHACK_CLAUDE_BINARY_PATH", &stub)
            .env("LIMIT_MESSAGE", line);
        let out = f.run(&mut c);
        assert_eq!(out.status.code(), Some(143), "{}", describe(&out));
        assert!(reasons(&out).is_empty(), "{}", describe(&out));
    }
}

/// What the supervisor says to the launcher it starts is not the client's, so
/// a launch nested in the client reports as any other.
#[test]
fn the_client_is_told_nothing_of_the_supervisors_settings() {
    let f = Fixture::new();
    let stub = f.root.join("settings");
    executable(
        &stub,
        "#!/bin/sh\ncase \"$1\" in --version) echo '2.1.319 (Claude Code)'; exit 0 ;; esac\n\
         env | grep '^AMPLIHACK_TURNED_AWAY' > \"$RECORD_DIR/settings\"\n\
         : > \"$RECORD_DIR/started\"\n",
    );
    let mut c = f.step();
    c.env("AMPLIHACK_CLAUDE_BINARY_PATH", &stub);
    let out = f.run(&mut c);
    assert!(out.status.success(), "{}", describe(&out));
    assert!(f.records.join("started").exists(), "{}", describe(&out));
    let told = std::fs::read_to_string(f.records.join("settings")).unwrap();
    assert_eq!(told, "", "{}", describe(&out));
}

/// A step with an earlier attempt that a signal ended has done work, whatever
/// the login it moved to met: with the wait off it keeps that attempt's
/// status and writes no reason line.
#[test]
fn a_limit_after_a_signalled_attempt_keeps_the_client_status() {
    let f = with_profiles();
    switch_on(&f);
    let stub = f.root.join("signalled-once");
    executable(
        &stub,
        "#!/bin/sh\ncase \"$1\" in --version) echo '2.1.319 (Claude Code)'; exit 0 ;; esac\n\
         n=$(( $(cat \"$RECORD_DIR/stub.count\" 2>/dev/null || echo 0) + 1 ))\n\
         echo \"$n\" > \"$RECORD_DIR/stub.count\"\n\
         printf '%s\\n' \"$LIMIT_MESSAGE\" >&2\n\
         [ \"$n\" = 1 ] && kill -TERM $$\nexit 1\n",
    );
    let mut c = f.step();
    c.env("AMPLIHACK_USAGE_LIMIT_WAIT", "0")
        .env("AMPLIHACK_CLAUDE_BINARY_PATH", &stub)
        .env("LIMIT_MESSAGE", LIMIT_TEXT)
        .env("CLAUDE_CONFIG_DIR", f.profiles.join("X"))
        .env("AMPLIHACK_CLAUDE_PROFILE", "X");
    let out = f.run(&mut c);
    let calls = std::fs::read_to_string(f.records.join("stub.count")).unwrap();
    assert_eq!(calls.trim(), "2", "{}", describe(&out));
    assert_eq!(out.status.code(), Some(1), "{}", describe(&out));
    assert!(reasons(&out).is_empty(), "{}", describe(&out));
}

/// The reason line starts a line of its own after a client message with no
/// final newline.
#[test]
fn the_reason_line_follows_an_unterminated_message_on_its_own_line() {
    for (message, reason) in [
        (NOT_LOGGED_IN, "reason=sign_in_rejected"),
        (RATE_429, "reason=rate_limit"),
        (
            LIMIT_TEXT,
            "reason=usage_limit kind=session reset=2026-10-18T15:30:00Z",
        ),
    ] {
        let f = Fixture::new();
        let stub = f.root.join("unterminated");
        executable(
            &stub,
            "#!/bin/sh\ncase \"$1\" in --version) echo '2.1.319 (Claude Code)'; exit 0 ;; esac\n\
             printf '%s' \"$LIMIT_MESSAGE\" >&2\nexit 1\n",
        );
        let mut c = f.step();
        c.env("AMPLIHACK_USAGE_LIMIT_WAIT", "0")
            .env("AMPLIHACK_CLAUDE_BINARY_PATH", &stub)
            .env("LIMIT_MESSAGE", message);
        let out = f.run(&mut c);
        assert_eq!(out.status.code(), Some(STATUS), "{}", describe(&out));
        assert_eq!(reasons(&out), vec![reason], "{}", describe(&out));
    }

    // With nothing for the launcher to write, the client's bytes are passed
    // on as they are.
    let f = Fixture::new();
    let stub = f.root.join("unterminated");
    executable(
        &stub,
        "#!/bin/sh\ncase \"$1\" in --version) echo '2.1.319 (Claude Code)'; exit 0 ;; esac\n\
         printf '%s' \"$LIMIT_MESSAGE\" >&2\nexit 7\n",
    );
    let mut c = f.step();
    c.env("AMPLIHACK_CLAUDE_BINARY_PATH", &stub)
        .env("LIMIT_MESSAGE", "error: the tests failed");
    let out = f.run(&mut c);
    assert_eq!(out.status.code(), Some(7), "{}", describe(&out));
    assert!(
        text(&out.stderr).ends_with("error: the tests failed"),
        "{}",
        describe(&out)
    );

    // With an overflow list set the launcher names the step's harness after
    // the client's message.
    let mut c = f.step();
    c.env("AMPLIHACK_CLAUDE_BINARY_PATH", &stub)
        .env("AMPLIHACK_OVERFLOW_HARNESSES", "codex")
        .env("AMPLIHACK_RECIPE_RUN_ID", "run-4219")
        .env("AMPLIHACK_RUN_DIR", &f.records)
        .env("LIMIT_MESSAGE", "error: the tests failed");
    let out = f.run(&mut c);
    assert_eq!(out.status.code(), Some(7), "{}", describe(&out));
    assert!(
        text(&out.stderr).contains("error: the tests failed\namplihack.recipe.agent_harness "),
        "{}",
        describe(&out)
    );

    // A step on an API-key login, whose key error the launcher hands on with
    // a line of its own.
    let f = Fixture::new();
    private_file(&f.home.join(".claude/.credentials.json"), "{}");
    let stub = f.root.join("unterminated");
    executable(
        &stub,
        "#!/bin/sh\ncase \"$1\" in --version) echo '2.1.319 (Claude Code)'; exit 0 ;; esac\n\
         printf '%s' \"$LIMIT_MESSAGE\" >&2\nexit 7\n",
    );
    let mut c = f.step();
    c.env("AMPLIHACK_CLAUDE_BINARY_PATH", &stub)
        .env("LIMIT_MESSAGE", RATE_429);
    let out = f.run(&mut c);
    assert_eq!(out.status.code(), Some(7), "{}", describe(&out));
    assert!(
        text(&out.stderr).contains(&format!("{RATE_429}\namplihack: ")),
        "{}",
        describe(&out)
    );
}

/// A gateway launch looks for its target before it starts anything.
#[test]
fn a_missing_gateway_target_is_turned_away() {
    for (program, variable) in [
        ("claude", "AMPLIHACK_CLAUDE_BINARY_PATH"),
        ("copilot", "AMPLIHACK_COPILOT_BINARY_PATH"),
    ] {
        let f = Fixture::new();
        let mut c = f.cmd(&[program, "--subprocess-safe", "--", "-p", "step"]);
        c.env(variable, f.root.join("absent"))
            .env("CLAUDE_BINARY_PATH", f.root.join("absent"))
            .env("COPILOT_BINARY_PATH", f.root.join("absent"));
        gateway(&mut c);
        let out = f.run(&mut c);
        assert_eq!(out.status.code(), Some(STATUS), "{}", describe(&out));
        assert_eq!(reasons(&out), vec!["reason=program_unavailable"]);
    }
}

/// A target that is there and cannot be routed is not a missing program.
#[test]
fn a_gateway_target_without_the_capability_keeps_the_status() {
    let f = Fixture::new();
    let stub = f.root.join("old-claude");
    executable(
        &stub,
        "#!/bin/sh\ncase \"$1\" in --version) echo '2.1.319 (Claude Code)' ;; esac\nexit 0\n",
    );
    let mut c = f.step();
    c.env("AMPLIHACK_CLAUDE_BINARY_PATH", &stub);
    gateway(&mut c);
    let out = f.run(&mut c);
    assert_eq!(out.status.code(), Some(1), "{}", describe(&out));
    assert!(reasons(&out).is_empty(), "{}", describe(&out));
}

fn gateway(c: &mut std::process::Command) {
    c.env("AMPLIHACK_LITELLM_ENDPOINT", "http://127.0.0.1:9")
        .env("AMPLIHACK_LITELLM_API_KEY", "test-key")
        .env("AMPLIHACK_LITELLM_MODEL", "gateway-routed-model");
}
