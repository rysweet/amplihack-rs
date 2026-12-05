//! Issue #3652: the runner built at the revision in
//! `claude-plugin/recipe-runner.rev` sets `AMPLIHACK_STEP_ID` on every agent
//! launch, and passes a step's `env` entries to that step's agent alone.
//!
//! ```text
//! amplihack recipe run <recipes>/issue-3652-step-env.yaml
//!   recipe-runner-rs
//!     with-env      an agent step with env: {AMPLIHACK_EXAMPLE: "1"}
//!     without-env   an agent step with no env field
//! ```
//!
//! Both steps reach a stand-in agent through the `amplihack` launcher, as a
//! real run does. The stand-in writes the two variables it sees to a file of
//! its own; each file is matched to its step by the step id it records, not
//! by launch order.
//!
//! There is no skip path and no `#[ignore]`: a skip would go green against a
//! runner that sets neither variable and prove nothing.

#![cfg(unix)]

use crate::isolated_amplihack::HOME_GUARD_ENV;
use crate::support::amplihack_bin::amplihack_bin;
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The variable the step's `env` field sets. The test command removes it, so
/// a value the stand-in records can only have come from the step.
const EXAMPLE_VAR: &str = "AMPLIHACK_EXAMPLE";

/// What the stand-in writes for a variable that is not set.
const UNSET: &str = "__UNSET__";

const RECIPE: &str = r#"name: "issue-3652-step-env"
description: "two agent steps, one with a step env field"
version: "1.0.0"
context: {}
steps:
  - id: "with-env"
    type: "agent"
    env:
      AMPLIHACK_EXAMPLE: "1"
    prompt: |
      Reply with the single word done and stop. Change nothing.
  - id: "without-env"
    type: "agent"
    prompt: |
      Reply with the single word done and stop. Change nothing.
"#;

/// A stand-in Claude CLI. It answers the launcher's `--version` probe,
/// drains stdin so the launcher's writer is never left on a full pipe,
/// writes two lines to a file of its own under `$AMPLIHACK_3652_ENV_DIR` and
/// prints `done`. It records no other variable.
const AGENT_STUB: &str = r#"#!/bin/sh
if [ "$1" = "--version" ]; then
  printf '%s\n' "2.1.319 (Claude Code)"
  exit 0
fi
cat > /dev/null
{
  printf 'AMPLIHACK_STEP_ID=%s\n' "${AMPLIHACK_STEP_ID-__UNSET__}"
  printf 'AMPLIHACK_EXAMPLE=%s\n' "${AMPLIHACK_EXAMPLE-__UNSET__}"
} > "$AMPLIHACK_3652_ENV_DIR/launch.$$"
printf 'done\n'
exit 0
"#;

/// The repository root, two levels above this crate's manifest.
fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("the repo root is two levels above the crate manifest")
        .to_path_buf()
}

struct Fixture {
    _tmp: tempfile::TempDir,
    project: PathBuf,
    home: PathBuf,
    amplihack_home: PathBuf,
    codex_home: PathBuf,
    tools: PathBuf,
    work_root: PathBuf,
    runner: PathBuf,
    agent: PathBuf,
    recipe: PathBuf,
    launches: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let runner = crate::pinned_runner::pinned_runner(&repo_root());
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
        let home = root.join("home");
        let amplihack_home = home.join(".amplihack");
        let tools = root.join("tools");
        let codex_home = root.join("codex-home");
        let launches = root.join("launches");
        let work_root = root.join("work");
        let recipes = root.join("recipes");
        for dir in [
            &home,
            &amplihack_home,
            &codex_home,
            &launches,
            &tools,
            &work_root,
            &recipes,
            &home.join("profiles"),
        ] {
            fs::create_dir_all(dir).unwrap();
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).unwrap();
        }
        let recipe = recipes.join("issue-3652-step-env.yaml");
        fs::write(&recipe, RECIPE).unwrap();

        let project = root.join("project");
        crate::support::git_fixture::init_with_commit(&project);
        fs::set_permissions(&project, fs::Permissions::from_mode(0o700)).unwrap();

        let agent = tools.join("claude");
        crate::support::exec_stub::write_executable(&agent, AGENT_STUB, 0o700);

        Self {
            _tmp: tmp,
            project,
            home,
            amplihack_home,
            codex_home,
            tools,
            work_root,
            runner,
            agent,
            recipe,
            launches,
        }
    }

    fn command(&self) -> Command {
        let path = format!("{}:/usr/local/bin:/usr/bin:/bin", self.tools.display());
        let mut c = crate::isolated_amplihack::isolated(amplihack_bin());
        c.args(["recipe", "run"])
            .arg(&self.recipe)
            .arg("-w")
            .arg(&self.project)
            .arg("--no-detach")
            .current_dir(&self.project)
            .env_remove(EXAMPLE_VAR)
            .env_remove("AMPLIHACK_STEP_ID")
            .env(HOME_GUARD_ENV, "1")
            .env("PATH", &path)
            .env("HOME", &self.home)
            .env("AMPLIHACK_HOME", &self.amplihack_home)
            .env("AMPLIHACK_CLAUDE_PROFILE_ROOT", self.home.join("profiles"))
            .env("AMPLIHACK_WORK_ROOT", &self.work_root)
            .env("CODEX_HOME", &self.codex_home)
            .env("RECIPE_RUNNER_RS_PATH", &self.runner)
            .env("AMPLIHACK_AGENT_BINARY", "claude")
            .env("AMPLIHACK_CLAUDE_BINARY_PATH", &self.agent)
            // The runner starts an agent step through the launcher, which it
            // looks for as plain `amplihack` on PATH unless named here.
            .env("AMPLIHACK_LAUNCHER_BINARY", amplihack_bin())
            .env("AMPLIHACK_3652_ENV_DIR", &self.launches)
            .env("AMPLIHACK_NONINTERACTIVE", "1")
            .env("AMPLIHACK_NO_FRESHNESS_CHECK", "1")
            .env("AMPLIHACK_SKIP_AUTO_INSTALL", "1")
            .env("AMPLIHACK_SKIP_POWER_STEERING", "1")
            .env("AMPLIHACK_SKIP_REFLECTION", "1")
            .env("AMPLIHACK_CLEANUP_ON_EXIT", "0")
            .env("AMPLIHACK_GOVERNOR", "off")
            .env("AMPLIHACK_USAGE_LIMIT_WAIT", "0")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        c
    }

    /// Runs the recipe and returns, for each launch, the step id the stand-in
    /// recorded and the value it recorded for `AMPLIHACK_EXAMPLE`, keyed by
    /// step id, with everything the run printed.
    fn run(&self) -> (BTreeMap<String, String>, String) {
        let output = self.command().output().expect("run amplihack recipe run");
        let shown = describe(&output, &self.launches);
        assert!(output.status.success(), "the run must succeed:\n{shown}");
        let mut by_step = BTreeMap::new();
        let mut count = 0;
        for entry in fs::read_dir(&self.launches).unwrap().flatten() {
            count += 1;
            let text = fs::read_to_string(entry.path()).unwrap();
            let value = |name: &str| {
                text.lines()
                    .find_map(|line| line.strip_prefix(&format!("{name}=")))
                    .unwrap_or_else(|| panic!("the stand-in records {name}:\n{shown}"))
                    .to_owned()
            };
            by_step.insert(value("AMPLIHACK_STEP_ID"), value(EXAMPLE_VAR));
        }
        assert_eq!(
            count, 2,
            "both agent steps must have launched, or this test proves nothing:\n{shown}"
        );
        (by_step, shown)
    }
}

fn describe(output: &std::process::Output, launches: &Path) -> String {
    let mut recorded = String::new();
    if let Ok(entries) = fs::read_dir(launches) {
        for entry in entries.flatten() {
            let text = fs::read_to_string(entry.path()).unwrap_or_default();
            recorded.push_str(&format!(
                "{}:\n{}",
                entry.file_name().to_string_lossy(),
                text
            ));
        }
    }
    format!(
        "exit {:?}\n--- stdout ---\n{}\n--- stderr ---\n{}\n--- agent launches ({}) ---\n{}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
        launches.display(),
        recorded
    )
}

#[test]
fn agent_step_launch_carries_step_id() {
    let f = Fixture::new();
    let (by_step, shown) = f.run();
    let ids: Vec<&str> = by_step.keys().map(String::as_str).collect();
    assert_eq!(
        ids,
        ["with-env", "without-env"],
        "each agent launch carries its own step id in AMPLIHACK_STEP_ID:\n{shown}"
    );
}

#[test]
fn step_env_reaches_agent_only_where_declared() {
    let f = Fixture::new();
    let (by_step, shown) = f.run();
    assert_eq!(
        by_step.get("with-env").map(String::as_str),
        Some("1"),
        "the step's env entry reaches its agent:\n{shown}"
    );
    assert_eq!(
        by_step.get("without-env").map(String::as_str),
        Some(UNSET),
        "a step without env starts its agent without the entry:\n{shown}"
    );
}
