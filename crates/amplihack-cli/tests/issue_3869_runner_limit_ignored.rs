//! Issue #3869: `AMPLIHACK_RECIPE_RUNNER_TIMEOUT_SECS` has no effect.
//!
//! A set value, valid or malformed, gives exactly one line naming the
//! variable across everything the run writes, attached or `--detach`, and the
//! run goes on: tmux and the runner are called and the run ends with the
//! runner's success, read from the `success` field of its JSON result. Unset, no line names it.
//!
//! The real `amplihack` binary runs with a temp `HOME`, a runner stub that
//! logs its call and succeeds at once, and a tmux stub that runs the pane's
//! command in the foreground (the pattern of `issue_2582_context_off_argv`),
//! so a detached run has finished when `recipe run --detach` returns.

#![cfg(target_os = "linux")]

use crate::isolated_amplihack::HOME_GUARD_ENV;
use crate::support::amplihack_bin::amplihack_bin;
use crate::support::wait::output_within;
use std::fs;
use std::path::PathBuf;
use std::process::{Output, Stdio};

const VAR: &str = "AMPLIHACK_RECIPE_RUNNER_TIMEOUT_SECS";

const RUNNER_STUB: &str = r#"#!/bin/sh
case "$1" in --capabilities) printf '%s\n' '{"schema_version":1,"version":"fixture","capabilities":["codex_exec","durable_recovery_v1"]}'; exit 0 ;; esac
printf '%s\n' "$*" >> "$CALL_LOG_DIR/runner.log"
printf '%s\n' '{"recipe_name":"issue-3869","success":true,"step_results":[],"context":{}}'
"#;

const TMUX_STUB: &str = r#"#!/bin/sh
printf '%s\n' "$1" >> "$CALL_LOG_DIR/tmux.log"
case "$1" in
  -V) exit 0 ;;
  has-session) exit 1 ;;
  new-session)
    shift
    while [ "$1" != -- ]; do shift; done
    shift
    "$@" >&2
    sh -c 'echo $$'
    exit 0 ;;
  kill-session) exit 0 ;;
esac
exit 1
"#;

const RECIPE: &str = "name: issue-3869\ndescription: no runner limit\nversion: 1.0.0\n\
context: {}\nsteps:\n  - id: noop\n    type: bash\n    command: \"true\"\n";

struct Fx {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    home: PathBuf,
    tools: PathBuf,
    logs: PathBuf,
}

impl Fx {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let fx = Self {
            home: root.join("home"),
            tools: root.join("tools"),
            logs: root.join("logs"),
            root,
            _tmp: tmp,
        };
        for d in [&fx.home.join(".amplihack"), &fx.tools, &fx.logs] {
            fs::create_dir_all(d).unwrap();
        }
        let tools = &fx.tools;
        crate::support::exec_stub::write_executable(
            &tools.join("recipe-runner-rs"),
            RUNNER_STUB,
            0o700,
        );
        crate::support::exec_stub::write_executable(&tools.join("tmux"), TMUX_STUB, 0o700);
        fs::write(fx.root.join("recipe.yaml"), RECIPE).unwrap();
        fx
    }

    fn run(&self, mode: &str, value: Option<&str>) -> Output {
        let mut c = crate::isolated_amplihack::isolated(amplihack_bin());
        c.args(["recipe", "run"])
            .arg(self.root.join("recipe.yaml"))
            .arg(mode)
            .args(["--format", "json"])
            .arg("-w")
            .arg(&self.root)
            .current_dir(&self.root)
            .env(HOME_GUARD_ENV, "1")
            .env(
                "PATH",
                format!("{}:/usr/local/bin:/usr/bin:/bin", self.tools.display()),
            )
            .env("HOME", &self.home)
            .env("AMPLIHACK_HOME", self.home.join(".amplihack"))
            .env("AMPLIHACK_WORK_ROOT", self.root.join("work"))
            .env("RECIPE_RUNNER_RS_PATH", self.tools.join("recipe-runner-rs"))
            .env("RECIPE_RUNNER_NO_UPDATE_CHECK", "1")
            .env("CALL_LOG_DIR", &self.logs)
            .env("AMPLIHACK_AGENT_BINARY", "claude")
            .env("AMPLIHACK_NONINTERACTIVE", "1")
            .env("AMPLIHACK_NO_FRESHNESS_CHECK", "1")
            .env("AMPLIHACK_SKIP_AUTO_INSTALL", "1")
            .env("AMPLIHACK_SKIP_POWER_STEERING", "1")
            .env("AMPLIHACK_SKIP_REFLECTION", "1")
            .env("AMPLIHACK_CLEANUP_ON_EXIT", "0")
            .env("AMPLIHACK_GOVERNOR", "off")
            .env("AMPLIHACK_USAGE_LIMIT_WAIT", "0")
            .env_remove(VAR)
            .stdin(Stdio::null());
        if let Some(value) = value {
            c.env(VAR, value);
        }
        output_within("amplihack recipe run to exit", &mut c)
    }

    fn log(&self, name: &str) -> String {
        fs::read_to_string(self.logs.join(format!("{name}.log"))).unwrap_or_default()
    }

    /// Every detached run's log, joined.
    fn run_logs(&self) -> String {
        let dir = self.home.join(".amplihack").join("recipe-logs");
        let mut text = String::new();
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            if entry.path().extension().is_some_and(|ext| ext == "log") {
                text.push_str(&fs::read_to_string(entry.path()).unwrap_or_default());
            }
        }
        text
    }
}

/// The `success` field of the run's JSON result for this fixture's recipe,
/// found anywhere in `text`.
fn result_success(text: &str) -> Option<bool> {
    text.match_indices('{').find_map(|(at, _)| {
        let value = serde_json::Deserializer::from_str(&text[at..])
            .into_iter::<serde_json::Value>()
            .next()?
            .ok()?;
        if value.get("recipe_name")?.as_str()? != "issue-3869" {
            return None;
        }
        value.get("success")?.as_bool()
    })
}

/// Runs once and returns the number of lines naming the variable across
/// stderr, stdout and every detached run's log, after checking that the run
/// succeeded and called the runner (and tmux, for `--detach`).
fn lines_naming_the_variable(mode: &str, value: Option<&str>) -> usize {
    let fx = Fx::new();
    let out = fx.run(mode, value);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    let logs = fx.run_logs();
    let all = format!("{stderr}\n{stdout}\n{logs}");
    let why =
        format!("{mode} {VAR}={value:?}\nstderr:\n{stderr}\nstdout:\n{stdout}\nlogs:\n{logs}");
    assert!(out.status.success(), "the run must succeed: {why}");
    assert!(
        !fx.log("runner").is_empty(),
        "the runner was not called: {why}"
    );
    // The result is on stdout for an attached run and in the run's log for a
    // detached one.
    let result = if mode == "--detach" {
        assert!(!fx.log("tmux").is_empty(), "tmux was not called: {why}");
        result_success(&logs)
    } else {
        result_success(&stdout)
    };
    assert_eq!(
        result,
        Some(true),
        "the run did not end with the runner's success: {why}"
    );
    all.lines().filter(|line| line.contains(VAR)).count()
}

/// T2 and T4: a set value, positive or malformed, gives one line and the run
/// goes on, attached and detached.
#[test]
fn a_set_value_gives_one_line_and_the_run_goes_on() {
    for mode in ["--no-detach", "--detach"] {
        for value in ["1", "6h"] {
            assert_eq!(
                lines_naming_the_variable(mode, Some(value)),
                1,
                "{mode} {VAR}={value}"
            );
        }
    }
}

/// T3: unset, no line names the variable and the run succeeds as before.
#[test]
fn unset_gives_no_line() {
    for mode in ["--no-detach", "--detach"] {
        assert_eq!(lines_naming_the_variable(mode, None), 0, "{mode}");
    }
}
