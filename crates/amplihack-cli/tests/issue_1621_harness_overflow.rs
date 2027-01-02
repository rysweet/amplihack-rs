//! Issue #1621: a recipe agent step that meets a usage limit with no Claude
//! login with room, or whose login Claude rejects, runs again from the start
//! on a configured overflow harness, and later steps return to Claude once
//! its limit wait would have ended.
//!
//! The real `amplihack` binary runs against stand-in `claude` and `codex`
//! binaries in a private `HOME`, with `AMPLIHACK_HOME` and `CODEX_HOME`
//! unset (the 1618 fixture clears the environment). No real login is read.
//! Each step is started in the recipe runner's Claude form, with its task on
//! a pipe. Results are read from the stand-ins' call records, the step
//! records in the run folder and the `key=value` fields of the log lines,
//! never from the wording of a message.

#![cfg(unix)]

use crate::issue_1618_fixture::{Fixture, SPEND_TEXT, describe, events, executable, toggle_login};
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::Command;

/// The stand-in `codex`. It answers the launcher's probes; otherwise it
/// counts its calls in `$RECORD_DIR/codex.count`, records its argv one per
/// line in `codex.argv.<n>` and its stdin in `codex.stdin.<n>`, then either
/// prints `$CODEX_LIMIT_MESSAGE` on stderr and exits 1 (or takes SIGTERM
/// with `$CODEX_TERM` set), or writes
/// `codex final <n>` to the `--output-last-message` file, prints a
/// transcript line on stdout and exits 0. With `$CODEX_FINAL` set it exits 0
/// without writing the final message: `skip` leaves the file as it found it,
/// `remove` deletes it and `symlink` puts a symlink in its place. With
/// `$CODEX_EXIT` set it fails with that status after reading its task.
const STUB_CODEX: &str = r#"#!/bin/sh
case "$1" in
  --version) echo 'codex-cli 0.166.0'; exit 0 ;;
  plugin)
    case "$2" in
      list) echo '{"installed":[]}' ;;
      *) echo '{"ok":true}' ;;
    esac
    exit 0 ;;
esac
n=$(( $(cat "$RECORD_DIR/codex.count" 2>/dev/null || echo 0) + 1 ))
echo "$n" > "$RECORD_DIR/codex.count"
: > "$RECORD_DIR/codex.argv.$n"
prev=
out=
for a in "$@"; do
  printf '%s\n' "$a" >> "$RECORD_DIR/codex.argv.$n"
  if [ "$prev" = "--output-last-message" ]; then out=$a; fi
  prev=$a
done
cat > "$RECORD_DIR/codex.stdin.$n"
if [ -n "$CODEX_EXIT" ]; then
  echo 'error: the task failed' >&2
  exit "$CODEX_EXIT"
fi
if [ -n "$CODEX_LIMIT_MESSAGE" ]; then
  printf '%s\n' "$CODEX_LIMIT_MESSAGE" >&2
  if [ -n "$CODEX_TERM" ]; then kill -TERM "$$"; fi
  exit 1
fi
case "${CODEX_FINAL:-}" in
  skip) ;;
  remove) rm -f -- "$out" ;;
  symlink) rm -f -- "$out"; ln -s "$RECORD_DIR/codex.count" "$out" ;;
  *) printf 'codex final %s\n' "$n" > "$out" ;;
esac
echo "codex transcript $n"
exit 0
"#;

/// Codex's own words for an exhausted workspace (issue #2911).
const CODEX_CREDITS: &str = "Your workspace is out of credits. Add credits to continue.";

/// Claude's words for a login it rejects, as `claude -p` prints them.
const NOT_LOGGED_IN: &str = "Not logged in · Please run /login";

const SYSTEM: &[u8] = b"You are a recipe step.\nFollow the rules.";
const TASK: &[u8] = b"Do the task.\n\nIMPORTANT: Proceed autonomously.";

const LINE_PREFIX: &str = "amplihack.recipe.agent_harness ";

struct Run {
    fx: Fixture,
    run_dir: PathBuf,
    log: PathBuf,
    system: PathBuf,
}

impl Run {
    /// A fixture with the `codex` stand-in installed and logged in, a run
    /// folder and a recipe log.
    fn new() -> Self {
        let fx = Fixture::new();
        executable(&fx.tools.join("codex"), STUB_CODEX);
        executable(
            &fx.tools.join("codex-code-mode-host"),
            "#!/bin/sh\nexit 0\n",
        );
        executable(&fx.tools.join("node"), "#!/bin/sh\necho v22.14.0\n");
        let run_dir = fx.root.join("run");
        fs::create_dir_all(&run_dir).unwrap();
        let log = fx.root.join("recipe.log");
        let system = fx.root.join("prompt").join("agent-system-prompt.md");
        fs::create_dir_all(system.parent().unwrap()).unwrap();
        fs::write(&system, SYSTEM).unwrap();
        let run = Self {
            fx,
            run_dir,
            log,
            system,
        };
        run.log_codex_in();
        run
    }

    fn log_codex_in(&self) {
        crate::issue_1618_fixture::private_file(
            &self.fx.home.join(".codex").join("auth.json"),
            "{}",
        );
    }

    /// Step `step` in the runner's Claude form, its task on a pipe, limited
    /// once with a spend limit (a capacity wait), with the harness tagged as
    /// the session's: not an explicit choice.
    fn step(&self, step: &str) -> Command {
        let system = self.system.display().to_string();
        let mut c = self.fx.cmd(&[
            "claude",
            "--subprocess-safe",
            "--",
            "--system-prompt-file",
            &system,
            "-p",
            "--model",
            "fast",
        ]);
        let (read, mut write) = std::io::pipe().unwrap();
        write.write_all(TASK).unwrap();
        drop(write);
        c.stdin(read)
            .env("STEP", step)
            .env("LIMIT_STEP", step)
            .env("LIMIT_MESSAGE", SPEND_TEXT)
            .env("AMPLIHACK_RECIPE_RUN_ID", "run-1621")
            .env("AMPLIHACK_RUN_DIR", &self.run_dir)
            .env("AMPLIHACK_RECIPE_LOG", &self.log)
            .env("AMPLIHACK_AGENT_BINARY", "claude")
            .env("AMPLIHACK_AGENT_BINARY_SOURCE", "session:claude");
        c
    }

    fn codex_count(&self) -> u32 {
        fs::read_to_string(self.fx.records.join("codex.count"))
            .map(|s| s.trim().parse().unwrap())
            .unwrap_or(0)
    }

    fn codex_argv(&self, n: u32) -> Vec<String> {
        fs::read_to_string(self.fx.records.join(format!("codex.argv.{n}")))
            .unwrap()
            .lines()
            .map(str::to_string)
            .collect()
    }

    fn codex_stdin(&self, n: u32) -> Vec<u8> {
        fs::read(self.fx.records.join(format!("codex.stdin.{n}"))).unwrap()
    }

    /// The step records, one JSON object per line.
    fn records(&self) -> Vec<serde_json::Value> {
        fs::read_to_string(self.run_dir.join("agent-harness.jsonl"))
            .unwrap_or_default()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    fn state_exists(&self) -> bool {
        self.run_dir.join("harness-overflow.json").exists()
    }

    /// The `key=value` fields of each overflow line in the recipe log, with
    /// the line's event word under `event`.
    fn log_lines(&self) -> Vec<BTreeMap<String, String>> {
        fs::read_to_string(&self.log)
            .unwrap_or_default()
            .lines()
            .filter_map(|l| l.strip_prefix(LINE_PREFIX))
            .map(fields)
            .collect()
    }
}

fn fields(line: &str) -> BTreeMap<String, String> {
    let mut words = line.split_whitespace();
    let mut out = BTreeMap::new();
    out.insert(
        "event".to_string(),
        words.next().unwrap_or_default().to_string(),
    );
    for w in words {
        if let Some((k, v)) = w.split_once('=') {
            out.insert(k.to_string(), v.to_string());
        }
    }
    out
}

fn has(lines: &[BTreeMap<String, String>], want: &[(&str, &str)]) -> bool {
    lines.iter().any(|l| {
        want.iter()
            .all(|(k, v)| l.get(*k).map(String::as_str) == Some(*v))
    })
}

fn waited_for_capacity(out: &std::process::Output) -> bool {
    events(out)
        .iter()
        .any(|l| l.starts_with("waiting_for_capacity "))
}

fn expected_envelope() -> Vec<u8> {
    let mut want = b"# System instructions\n".to_vec();
    want.extend_from_slice(SYSTEM);
    want.extend_from_slice(b"\n\n# Task instructions\n");
    want.extend_from_slice(TASK);
    want
}

#[test]
fn with_the_switch_unset_the_step_waits_as_now() {
    let r = Run::new();
    let mut c = r.step("1");
    let out = r.fx.run_with_a_login_change_per_open_wait(&mut c);
    assert!(out.status.success(), "{}", describe(&out));
    assert!(waited_for_capacity(&out), "{}", describe(&out));
    assert_eq!(r.fx.count("1"), 2, "{}", describe(&out));
    assert_eq!(r.codex_count(), 0, "{}", describe(&out));
    assert!(r.records().is_empty());
    assert!(!r.state_exists());
    assert!(r.log_lines().is_empty());
}

#[test]
fn with_the_switch_set_the_step_runs_on_codex_with_the_same_prompt_and_tier() {
    let r = Run::new();
    let mut c = r.step("1");
    c.env("AMPLIHACK_OVERFLOW_HARNESSES", "codex");
    let out = r.fx.run(&mut c);
    assert!(out.status.success(), "{}", describe(&out));
    assert!(!waited_for_capacity(&out), "{}", describe(&out));
    assert_eq!(r.fx.count("1"), 1, "{}", describe(&out));
    assert_eq!(r.codex_count(), 1, "{}", describe(&out));

    // The same prompt: the runner's Codex envelope of the same system
    // prompt and task, and the task Claude was given.
    assert_eq!(r.codex_stdin(1), expected_envelope());
    assert_eq!(
        r.fx.call("1", 1)["STDIN"],
        crate::issue_1618_fixture::sha256_hex(TASK)
    );
    // The step's result is Codex's final message.
    assert_eq!(
        crate::issue_1618_fixture::claude_stdout(&out),
        "codex final 1\n"
    );

    // The same tier: Codex is started exactly as a Codex step that asks for
    // `fast` is, apart from where its final message goes.
    let argv = without_final_path(r.codex_argv(1));
    assert!(argv.iter().any(|a| a == "exec"), "{argv:?}");
    assert_eq!(argv.last().map(String::as_str), Some("-"));
    assert_eq!(argv, direct_codex_argv(&r, "fast"));

    let records = r.records();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0]["harness"], "codex");
    assert_eq!(records[0]["overflow_from"], "claude");
    assert_eq!(records[0]["overflow_reason"], "spend_limit");
    let lines = r.log_lines();
    assert!(
        has(
            &lines,
            &[
                ("event", "overflow"),
                ("from", "claude"),
                ("to", "codex"),
                ("reason", "spend_limit")
            ]
        ),
        "{lines:?}"
    );
    assert!(
        has(
            &lines,
            &[
                ("event", "step"),
                ("harness", "codex"),
                ("overflow_from", "claude")
            ]
        ),
        "{lines:?}"
    );
    assert!(r.state_exists());
}

/// `argv` with the value after `--output-last-message` replaced, so two
/// launches that write their final message to different files compare.
fn without_final_path(mut argv: Vec<String>) -> Vec<String> {
    if let Some(i) = argv.iter().position(|a| a == "--output-last-message")
        && let Some(path) = argv.get_mut(i + 1)
    {
        *path = "<final>".to_string();
    }
    argv
}

/// The arguments Codex receives for a Codex step asking for `tier`, run
/// directly as the recipe runner starts one.
fn direct_codex_argv(r: &Run, tier: &str) -> Vec<String> {
    let final_message = r.fx.root.join("direct.final");
    let fm = final_message.display().to_string();
    let mut c = r.fx.cmd(&[
        "codex",
        "--",
        "exec",
        "--output-last-message",
        &fm,
        "--model",
        tier,
        "-",
    ]);
    c.env("AMPLIHACK_RECIPE_RUN_ID", "run-1621")
        .env("AMPLIHACK_AGENT_BINARY", "codex")
        .env("RECORD_DIR", r.fx.root.join("direct"));
    fs::create_dir_all(r.fx.root.join("direct")).unwrap();
    let out = r.fx.run(&mut c);
    assert!(out.status.success(), "{}", describe(&out));
    let argv: Vec<String> = fs::read_to_string(r.fx.root.join("direct").join("codex.argv.1"))
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect();
    without_final_path(argv)
}

#[test]
fn later_steps_stay_on_codex_until_a_login_change_returns_them_to_claude() {
    let r = Run::new();
    // The key in the user config, rather than the variable.
    r.fx.write_config("[agent]\noverflow_harnesses = [\"codex\"]\n");
    let out = r.fx.run(&mut r.step("1"));
    assert!(out.status.success(), "{}", describe(&out));
    assert_eq!(r.codex_count(), 1, "{}", describe(&out));

    // Nothing has changed: step 2 starts on Codex and never calls Claude.
    let out = r.fx.run(&mut r.step("2"));
    assert!(out.status.success(), "{}", describe(&out));
    assert_eq!(r.fx.count("2"), 0, "{}", describe(&out));
    assert_eq!(r.codex_count(), 2, "{}", describe(&out));
    assert_eq!(r.codex_stdin(2), expected_envelope());

    // The login changes: step 3 runs on Claude again.
    toggle_login(&r.fx.config);
    let mut c = r.step("3");
    c.env("LIMIT_CALLS", "0");
    let out = r.fx.run(&mut c);
    assert!(out.status.success(), "{}", describe(&out));
    assert_eq!(r.fx.count("3"), 1, "{}", describe(&out));
    assert_eq!(r.codex_count(), 2, "{}", describe(&out));
    assert!(!r.state_exists());

    let harnesses: Vec<String> = r
        .records()
        .iter()
        .map(|v| v["harness"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(harnesses, ["codex", "codex", "claude"]);
    assert!(has(
        &r.log_lines(),
        &[
            ("event", "returned"),
            ("to", "claude"),
            ("reason", "login_changed")
        ]
    ));
}

#[test]
fn an_explicit_harness_choice_is_never_overridden() {
    // An untagged variable, as a run or a step sets it.
    let r = Run::new();
    let mut c = r.step("1");
    c.env("AMPLIHACK_OVERFLOW_HARNESSES", "codex")
        .env_remove("AMPLIHACK_AGENT_BINARY_SOURCE");
    let out = r.fx.run_with_a_login_change_per_open_wait(&mut c);
    assert!(out.status.success(), "{}", describe(&out));
    assert!(waited_for_capacity(&out), "{}", describe(&out));
    assert_eq!(r.codex_count(), 0, "{}", describe(&out));
    assert_eq!(r.fx.count("1"), 2);
    assert!(has(
        &r.log_lines(),
        &[("event", "skipped"), ("reason", "explicit_choice")]
    ));
    assert_eq!(r.records()[0]["harness"], "claude");

    // `agent.binary` in the user config, and the value it exported.
    let r = Run::new();
    r.fx.write_config("[agent]\nbinary = \"claude\"\n");
    let mut c = r.step("1");
    c.env("AMPLIHACK_OVERFLOW_HARNESSES", "codex")
        .env("AMPLIHACK_AGENT_BINARY_SOURCE", "user_config:claude");
    let out = r.fx.run_with_a_login_change_per_open_wait(&mut c);
    assert!(out.status.success(), "{}", describe(&out));
    assert!(waited_for_capacity(&out), "{}", describe(&out));
    assert_eq!(r.codex_count(), 0, "{}", describe(&out));
}

#[test]
fn with_the_overflow_harness_not_logged_in_the_step_waits_as_now() {
    let r = Run::new();
    fs::remove_file(r.fx.home.join(".codex").join("auth.json")).unwrap();
    let mut c = r.step("1");
    c.env("AMPLIHACK_OVERFLOW_HARNESSES", "codex");
    let out = r.fx.run_with_a_login_change_per_open_wait(&mut c);
    assert!(out.status.success(), "{}", describe(&out));
    assert!(waited_for_capacity(&out), "{}", describe(&out));
    assert_eq!(r.codex_count(), 0, "{}", describe(&out));
    assert_eq!(r.fx.count("1"), 2);
    assert!(has(
        &r.log_lines(),
        &[
            ("event", "skipped"),
            ("harness", "codex"),
            ("reason", "not_logged_in")
        ]
    ));
}

#[test]
fn the_variable_set_to_off_turns_off_a_configured_key() {
    let r = Run::new();
    r.fx.write_config("[agent]\noverflow_harnesses = [\"codex\"]\n");
    let mut c = r.step("1");
    c.env("AMPLIHACK_OVERFLOW_HARNESSES", "off");
    let out = r.fx.run_with_a_login_change_per_open_wait(&mut c);
    assert!(out.status.success(), "{}", describe(&out));
    assert!(waited_for_capacity(&out), "{}", describe(&out));
    assert_eq!(r.codex_count(), 0, "{}", describe(&out));
    assert!(r.records().is_empty());
}

#[test]
fn a_rejected_login_runs_on_codex_only_with_the_switch_set() {
    let r = Run::new();
    let mut c = r.step("1");
    c.env("LIMIT_MESSAGE", NOT_LOGGED_IN);
    let out = r.fx.run(&mut c);
    assert!(!out.status.success(), "{}", describe(&out));
    assert_eq!(r.codex_count(), 0, "{}", describe(&out));
    assert_eq!(r.fx.count("1"), 1);

    let r = Run::new();
    let mut c = r.step("1");
    c.env("LIMIT_MESSAGE", NOT_LOGGED_IN)
        .env("AMPLIHACK_OVERFLOW_HARNESSES", "codex");
    let out = r.fx.run(&mut c);
    assert!(out.status.success(), "{}", describe(&out));
    assert_eq!(r.fx.count("1"), 1, "{}", describe(&out));
    assert_eq!(r.codex_count(), 1, "{}", describe(&out));
    assert_eq!(r.codex_stdin(1), expected_envelope());
    let records = r.records();
    assert_eq!(records[0]["harness"], "codex");
    assert_eq!(records[0]["overflow_reason"], "login_rejected");
}

#[test]
fn a_rejected_login_beside_a_work_failure_still_moves_the_step() {
    let r = Run::new();
    r.fx.write_config("[agent]\noverflow_harnesses = [\"codex\"]\n");
    let message = format!("{NOT_LOGGED_IN}\ntest result: FAILED");
    let mut c = r.step("1");
    c.env("LIMIT_MESSAGE", &message).env("LIMIT_EXIT", "7");
    let out = r.fx.run(&mut c);
    assert!(out.status.success(), "{}", describe(&out));
    assert_eq!(r.records()[0]["overflow_reason"], "login_rejected");
    assert_eq!(r.codex_stdin(1), expected_envelope());
    assert!(r.state_exists());

    // The same rejection on the saved overflow program returns the task to Claude.
    let mut c = r.step("2");
    c.env("CODEX_LIMIT_MESSAGE", message)
        .env("LIMIT_CALLS", "0");
    let out = r.fx.run(&mut c);
    assert!(out.status.success(), "{}", describe(&out));
    assert!(has(
        &r.log_lines(),
        &[("event", "overflow_ended"), ("reason", "login_rejected")]
    ));
    assert_eq!(r.records()[1]["harness"], "claude");
    assert_eq!(
        r.fx.call("2", 1)["STDIN"],
        crate::issue_1618_fixture::sha256_hex(TASK)
    );
    assert!(!r.state_exists());
}

#[test]
fn a_client_signal_after_a_rejected_login_still_moves_the_step() {
    let r = Run::new();
    let stub = r.fx.root.join("signalled");
    executable(
        &stub,
        "#!/bin/sh\ncase \"$1\" in --version) echo '2.1.319 (Claude Code)'; exit 0 ;; esac\n\
         printf '%s\\n' \"$LIMIT_MESSAGE\" >&2\nkill -TERM $$\n",
    );
    let mut c = r.step("1");
    c.env("AMPLIHACK_OVERFLOW_HARNESSES", "codex")
        .env("AMPLIHACK_CLAUDE_BINARY_PATH", &stub)
        .env("LIMIT_MESSAGE", NOT_LOGGED_IN);
    let out = r.fx.run(&mut c);
    assert!(out.status.success(), "{}", describe(&out));
    assert_eq!(r.records()[0]["overflow_reason"], "login_rejected");
    assert_eq!(r.codex_stdin(1), expected_envelope());
}

#[test]
fn a_client_signal_after_a_limit_on_codex_still_ends_overflow() {
    // With no limit the step reports the signal. With a limit it returns
    // the original rejection because the overflow program was spent.
    for (message, status) in [("ordinary failure", 143), (CODEX_CREDITS, 7)] {
        let r = Run::new();
        let mut c = r.step("1");
        c.env("AMPLIHACK_OVERFLOW_HARNESSES", "codex")
            .env("LIMIT_MESSAGE", NOT_LOGGED_IN)
            .env("LIMIT_EXIT", "7")
            .env("CODEX_LIMIT_MESSAGE", message)
            .env("CODEX_TERM", "1");
        let out = r.fx.run(&mut c);
        assert_eq!(out.status.code(), Some(status), "{}", describe(&out));
        assert_eq!(r.state_exists(), status == 143, "{}", describe(&out));
        assert_eq!(
            has(
                &r.log_lines(),
                &[("event", "overflow_ended"), ("reason", "usage_limit")]
            ),
            status == 7,
            "{}",
            describe(&out)
        );
    }
}

#[test]
fn a_limit_on_codex_sends_the_step_back_to_the_claude_wait() {
    let r = Run::new();
    let mut c = r.step("1");
    c.env("AMPLIHACK_OVERFLOW_HARNESSES", "codex")
        .env("CODEX_LIMIT_MESSAGE", CODEX_CREDITS);
    let out = r.fx.run_with_a_login_change_per_open_wait(&mut c);
    assert!(out.status.success(), "{}", describe(&out));
    assert_eq!(r.codex_count(), 1, "{}", describe(&out));
    assert!(waited_for_capacity(&out), "{}", describe(&out));
    assert_eq!(r.fx.count("1"), 2, "{}", describe(&out));
    assert!(!r.state_exists());
    assert!(has(
        &r.log_lines(),
        &[
            ("event", "overflow_ended"),
            ("harness", "codex"),
            ("reason", "usage_limit")
        ]
    ));
    assert_eq!(r.records()[0]["harness"], "claude");
}

#[test]
fn a_codex_success_with_no_final_message_fails_the_step() {
    for (how, why) in [
        ("skip", "empty"),
        ("remove", "missing"),
        ("symlink", "unreadable"),
    ] {
        let r = Run::new();
        let mut c = r.step("1");
        c.env("AMPLIHACK_OVERFLOW_HARNESSES", "codex")
            .env("CODEX_FINAL", how);
        let out = r.fx.run(&mut c);
        assert!(!out.status.success(), "{how}: {}", describe(&out));
        assert_eq!(r.codex_count(), 1, "{how}: {}", describe(&out));
        assert_eq!(
            crate::issue_1618_fixture::claude_stdout(&out),
            "",
            "{how}: {}",
            describe(&out)
        );
        let lines = r.log_lines();
        assert!(
            has(
                &lines,
                &[
                    ("event", "no_final_message"),
                    ("harness", "codex"),
                    ("reason", why)
                ]
            ),
            "{how}: {lines:?}"
        );
        assert_eq!(r.records()[0]["harness"], "codex", "{how}");
        // A symlink in its place is removed, never followed.
        assert_eq!(
            fs::read_to_string(r.fx.records.join("codex.count")).unwrap(),
            "1\n",
            "{how}"
        );
    }
}

#[test]
fn a_failed_step_whose_answer_mentions_a_login_does_not_overflow() {
    // The model quotes Claude's own line part way through its answer and
    // writes about logins in its closing line, then the step fails for its
    // own reasons. Run again on Codex, it would repeat what it already did.
    let r = Run::new();
    let mut c = r.step("1");
    c.env("AMPLIHACK_OVERFLOW_HARNESSES", "codex")
        .env("LIMIT_MESSAGE", "Error: 3 of 40 tests failed")
        .env(
            "STDOUT_TEXT",
            format!(
                "The CLI printed:\n{NOT_LOGGED_IN}\nI changed the handler so a user who is \
                 not logged in is sent to /login, but the tests still fail."
            ),
        );
    let out = r.fx.run(&mut c);
    assert!(!out.status.success(), "{}", describe(&out));
    assert_eq!(r.fx.count("1"), 1, "{}", describe(&out));
    assert_eq!(r.codex_count(), 0, "{}", describe(&out));
    let lines = r.log_lines();
    assert!(!has(&lines, &[("event", "overflow")]), "{lines:?}");
    assert_eq!(r.records()[0]["harness"], "claude");
}

/// Once the launcher's own overflow has launched an attempt for a step, the
/// step does not end as turned away, so no caller moves it a second time.
/// With no attempt launched, it does.
#[test]
fn a_step_the_launcher_moved_is_not_reported_as_turned_away() {
    const LINE: &str = "amplihack.launch.turned_away ";
    let stderr = |out: &std::process::Output| String::from_utf8_lossy(&out.stderr).into_owned();

    let r = Run::new();
    let mut c = r.step("1");
    c.env("LIMIT_MESSAGE", NOT_LOGGED_IN)
        .env("AMPLIHACK_OVERFLOW_HARNESSES", "codex")
        .env("CODEX_LIMIT_MESSAGE", CODEX_CREDITS);
    let out = r.fx.run(&mut c);
    assert_eq!(r.codex_count(), 1, "{}", describe(&out));
    assert_eq!(out.status.code(), Some(1), "{}", describe(&out));
    assert!(!stderr(&out).contains(LINE), "{}", describe(&out));

    let r = Run::new();
    fs::remove_file(r.fx.home.join(".codex").join("auth.json")).unwrap();
    let mut c = r.step("1");
    c.env("LIMIT_MESSAGE", NOT_LOGGED_IN)
        .env("AMPLIHACK_OVERFLOW_HARNESSES", "codex");
    let out = r.fx.run(&mut c);
    assert_eq!(r.codex_count(), 0, "{}", describe(&out));
    assert_eq!(out.status.code(), Some(83), "{}", describe(&out));
    assert!(stderr(&out).contains(LINE), "{}", describe(&out));
}

/// An overflow attempt whose own launcher finds no runnable program writes no
/// reason line of its own, and the step ends as the first program left it. On
/// the saved path, where the step starts on the overflow harness, the step
/// then goes on to the primary.
#[test]
fn an_overflow_launch_turned_away_is_not_reported_for_the_step() {
    const LINE: &str = "amplihack.launch.turned_away ";
    let stderr = |out: &std::process::Output| String::from_utf8_lossy(&out.stderr).into_owned();
    // Present, so overflow picks it; unusable, so the launch of it fails.
    let broken = |r: &Run| {
        let path = r.fx.root.join("broken-codex");
        executable(&path, "#!/bin/sh\nexit 1\n");
        path
    };

    let r = Run::new();
    let mut c = r.step("1");
    c.env("LIMIT_MESSAGE", NOT_LOGGED_IN)
        .env("AMPLIHACK_OVERFLOW_HARNESSES", "codex")
        .env("AMPLIHACK_CODEX_BINARY_PATH", broken(&r));
    let out = r.fx.run(&mut c);
    assert_eq!(out.status.code(), Some(1), "{}", describe(&out));
    assert!(!stderr(&out).contains(LINE), "{}", describe(&out));
    assert!(has(
        &r.log_lines(),
        &[("event", "overflow_ended"), ("harness", "codex")]
    ));

    // The saved path.
    let r = Run::new();
    r.fx.write_config("[agent]\noverflow_harnesses = [\"codex\"]\n");
    let out = r.fx.run(&mut r.step("1"));
    assert!(out.status.success(), "{}", describe(&out));
    let mut c = r.step("2");
    c.env("LIMIT_CALLS", "0")
        .env("AMPLIHACK_CODEX_BINARY_PATH", broken(&r));
    let out = r.fx.run(&mut c);
    assert!(out.status.success(), "{}", describe(&out));
    assert_eq!(r.fx.count("2"), 1, "{}", describe(&out));
    assert!(!stderr(&out).contains(LINE), "{}", describe(&out));
    // Step 2 did try the overflow harness before it went to the primary.
    assert!(has(
        &r.log_lines(),
        &[
            ("event", "overflow_ended"),
            ("harness", "codex"),
            ("reason", "program_unavailable")
        ]
    ));
}

/// A client that exits 83 by itself started and may have worked: it is not a
/// launcher's refusal. The status is kept, no reason line is written and the
/// step is not run again.
#[test]
fn a_client_that_exits_83_itself_is_not_a_refusal() {
    const LINE: &str = "amplihack.launch.turned_away ";
    let stderr = |out: &std::process::Output| String::from_utf8_lossy(&out.stderr).into_owned();

    // On the saved path the overflow client's result is the step's.
    let r = Run::new();
    r.fx.write_config("[agent]\noverflow_harnesses = [\"codex\"]\n");
    let out = r.fx.run(&mut r.step("1"));
    assert!(out.status.success(), "{}", describe(&out));
    let mut c = r.step("2");
    c.env("LIMIT_CALLS", "0").env("CODEX_EXIT", "83");
    let out = r.fx.run(&mut c);
    assert_eq!(out.status.code(), Some(83), "{}", describe(&out));
    assert_eq!(r.codex_count(), 2, "{}", describe(&out));
    assert_eq!(r.fx.count("2"), 0, "{}", describe(&out));
    assert!(!stderr(&out).contains(LINE), "{}", describe(&out));

    // The primary's own 83, after an overflow attempt that was spent.
    let r = Run::new();
    let mut c = r.step("1");
    c.env("LIMIT_MESSAGE", NOT_LOGGED_IN)
        .env("LIMIT_EXIT", "83")
        .env("AMPLIHACK_OVERFLOW_HARNESSES", "codex")
        .env("CODEX_LIMIT_MESSAGE", CODEX_CREDITS);
    let out = r.fx.run(&mut c);
    assert_eq!(r.codex_count(), 1, "{}", describe(&out));
    assert_eq!(out.status.code(), Some(83), "{}", describe(&out));
    assert!(!stderr(&out).contains(LINE), "{}", describe(&out));
}

/// An eligible step and target. With overflow off a limit with the wait off
/// is turned away, and so is a rejected sign-in, which with the configured
/// list would have moved the step.
#[test]
fn overflow_off_turns_a_limit_away_from_an_eligible_target() {
    let r = Run::new();
    r.fx.write_config("[agent]\noverflow_harnesses = [\"codex\"]\n");
    let mut c = r.step("1");
    c.env("AMPLIHACK_OVERFLOW_HARNESSES", "off")
        .env("AMPLIHACK_USAGE_LIMIT_WAIT", "0");
    let out = r.fx.run(&mut c);
    assert_eq!(out.status.code(), Some(83), "{}", describe(&out));
    assert_eq!(r.codex_count(), 0, "{}", describe(&out));
    assert!(
        String::from_utf8_lossy(&out.stderr)
            .contains("amplihack.launch.turned_away reason=usage_limit kind=spend"),
        "{}",
        describe(&out)
    );

    let r = Run::new();
    r.fx.write_config("[agent]\noverflow_harnesses = [\"codex\"]\n");
    let mut c = r.step("1");
    c.env("LIMIT_MESSAGE", NOT_LOGGED_IN)
        .env("AMPLIHACK_OVERFLOW_HARNESSES", "off");
    let out = r.fx.run(&mut c);
    assert_eq!(out.status.code(), Some(83), "{}", describe(&out));
    assert_eq!(r.codex_count(), 0, "{}", describe(&out));
    assert!(
        String::from_utf8_lossy(&out.stderr)
            .contains("amplihack.launch.turned_away reason=sign_in_rejected"),
        "{}",
        describe(&out)
    );
}
