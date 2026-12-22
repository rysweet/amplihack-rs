//! Issue #2804: a recipe agent step launches on the model its tier maps to,
//! even when `AMPLIHACK_DEFAULT_MODEL` is set in the environment the run
//! inherited. A run pins one model for its steps through
//! `AMPLIHACK_FORCE_MODEL` or `model.force`, and the run summary then says
//! which setting chose each launch's model.
//!
//! The first two tests run a fixture recipe, one `fast` agent step and one
//! `strong` agent step, through the runner built at the revision in
//! `claude-plugin/recipe-runner.rev`, against a stub agent CLI that records
//! the argv and the stdin it receives. The others launch `amplihack claude`
//! directly with `AMPLIHACK_RECIPE_RUN_ID` set, as the runner sets it on
//! every step, for the two paths where no tier chooses the model.
//!
//! Every child starts through `isolated`, which clears the environment, and
//! each command also removes `AMPLIHACK_DEFAULT_MODEL`,
//! `AMPLIHACK_FORCE_MODEL` and `ANTHROPIC_MODEL` by name, so only a value a
//! test sets is passed to it. Every path a run reads or writes is under the test's
//! own temp dir.

#![cfg(unix)]

use crate::isolated_amplihack::HOME_GUARD_ENV;
use crate::support::amplihack_bin::amplihack_bin;
use crate::support::tier_harness;
use amplihack_cli::commands::launch::ModelSetBy;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};

/// The models the shipped `claude` column gives `fast` and `strong`, and
/// amplihack's built-in default. Written out rather than read from the
/// crate: these tests are about what a process receives, so they must fail if
/// the shipped mapping changes under them.
const FAST_MODEL: &str = "claude-haiku-5-5";
const STRONG_MODEL: &str = "claude-opus-5-6[1m]";
const BUILT_IN_DEFAULT: &str = "claude-opus-5-6[1m]";

/// A Claude id the shell that started the run exported, which is neither
/// tier's model.
const INHERITED_MODEL: &str = "claude-sonnet-5-5";

/// The three variables a host's shell could set that change a launch's
/// model. Removed from every child unless the test sets one itself.
const MODEL_VARS: [&str; 3] = [
    "AMPLIHACK_DEFAULT_MODEL",
    "AMPLIHACK_FORCE_MODEL",
    "ANTHROPIC_MODEL",
];

/// A run id of the shape the recipe runner sets on every step it starts.
const RUN_ID: &str = "20261201-000000-issue2804";

/// Words that appear only in one step's prompt, so a recorded launch says
/// which step it was.
const FAST_STEP_WORD: &str = "issue-2804-fast-step";
const STRONG_STEP_WORD: &str = "issue-2804-strong-step";

const RECIPE: &str = r#"name: "issue-2804-two-tiers"
description: "one fast agent step and one strong agent step"
version: "1.0.0"
context: {}
steps:
  - id: "step-01-fast"
    type: "agent"
    model: "fast"
    prompt: |
      issue-2804-fast-step. Reply with the single word done and stop.
  - id: "step-02-strong"
    type: "agent"
    model: "strong"
    prompt: |
      issue-2804-strong-step. Reply with the single word done and stop.
"#;

/// A fake Claude Code. It answers the launcher's `--version` probe, writes
/// its argv NUL-separated and its stdin to two files of its own under
/// `$AMPLIHACK_2804_LAUNCH_DIR`, and prints `done`.
const AGENT_STUB: &str = r#"#!/bin/sh
if [ "$1" = "--version" ]; then
  printf '%s\n' "2.1.329 (Claude Code)"
  exit 0
fi
umask 077
for a in "$@"; do printf '%s\000' "$a"; done > "$AMPLIHACK_2804_LAUNCH_DIR/launch.$$.argv"
cat > "$AMPLIHACK_2804_LAUNCH_DIR/launch.$$.stdin"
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

/// One launch the stub recorded.
struct Launch {
    argv: Vec<String>,
    stdin: String,
}

impl Launch {
    /// The value of the last `--model` on the command line.
    fn model(&self) -> Option<&str> {
        let mut found = None;
        let mut args = self.argv.iter();
        while let Some(arg) = args.next() {
            if arg == "--model" {
                found = args.next().map(String::as_str);
            } else if let Some(value) = arg.strip_prefix("--model=") {
                found = Some(value);
            }
        }
        found
    }

    /// Whether the step's prompt, on stdin or the command line, has `word`.
    fn is_step(&self, word: &str) -> bool {
        self.stdin.contains(word) || self.argv.iter().any(|a| a.contains(word))
    }
}

struct RunnerFixture {
    _tmp: tempfile::TempDir,
    project: PathBuf,
    home: PathBuf,
    tools: PathBuf,
    work_root: PathBuf,
    runner: PathBuf,
    agent: PathBuf,
    recipe: PathBuf,
    launches: PathBuf,
}

impl RunnerFixture {
    fn new() -> Self {
        let runner = crate::pinned_runner::pinned_runner(&repo_root());
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
        let home = root.join("home");
        let tools = root.join("tools");
        let launches = root.join("launches");
        let work_root = root.join("work");
        let recipes = root.join("recipes");
        for dir in [
            &home,
            &home.join(".amplihack"),
            &home.join("profiles"),
            &tools,
            &launches,
            &work_root,
            &recipes,
        ] {
            fs::create_dir_all(dir).unwrap();
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).unwrap();
        }
        let recipe = recipes.join("issue-2804-two-tiers.yaml");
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
            tools,
            work_root,
            runner,
            agent,
            recipe,
            launches,
        }
    }

    /// `amplihack recipe run` on the fixture recipe, with `model_env` the
    /// only model variables the run inherits.
    fn run(&self, model_env: &[(&str, &str)]) -> (Vec<Launch>, Output) {
        let path = format!("{}:/usr/local/bin:/usr/bin:/bin", self.tools.display());
        let mut c = crate::isolated_amplihack::isolated(amplihack_bin());
        c.args(["recipe", "run"])
            .arg(&self.recipe)
            .arg("-w")
            .arg(&self.project)
            .arg("--no-detach")
            .current_dir(&self.project)
            .env(HOME_GUARD_ENV, "1")
            .env("PATH", &path)
            .env("HOME", &self.home)
            .env_remove("AMPLIHACK_HOME")
            .env_remove("CODEX_HOME")
            .env("AMPLIHACK_CLAUDE_PROFILE_ROOT", self.home.join("profiles"))
            .env("AMPLIHACK_WORK_ROOT", &self.work_root)
            .env("RECIPE_RUNNER_RS_PATH", &self.runner)
            .env("AMPLIHACK_AGENT_BINARY", "claude")
            .env("AMPLIHACK_CLAUDE_BINARY_PATH", &self.agent)
            // The runner starts an agent step through the wrapper, which is
            // what turns the tier word into a model id.
            .env("AMPLIHACK_LAUNCHER_BINARY", amplihack_bin())
            .env("AMPLIHACK_2804_LAUNCH_DIR", &self.launches)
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
        for name in MODEL_VARS {
            c.env_remove(name);
        }
        for (name, value) in model_env {
            c.env(name, value);
        }
        let output = c.output().expect("run amplihack recipe run");
        let launches = self.launches();
        assert!(
            output.status.success(),
            "the run must succeed:\n{}",
            shown(&output, &launches)
        );
        assert_eq!(
            launches.len(),
            2,
            "both agent steps must have launched, or this test proves nothing:\n{}",
            shown(&output, &launches)
        );
        (launches, output)
    }

    fn launches(&self) -> Vec<Launch> {
        let Ok(entries) = fs::read_dir(&self.launches) else {
            return Vec::new();
        };
        let mut argv_files: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|ext| ext == "argv"))
            .collect();
        argv_files.sort();
        argv_files
            .iter()
            .map(|path| Launch {
                argv: fs::read(path)
                    .unwrap_or_default()
                    .split(|b| *b == 0)
                    .filter(|word| !word.is_empty())
                    .map(|word| String::from_utf8_lossy(word).into_owned())
                    .collect(),
                stdin: fs::read_to_string(path.with_extension("stdin")).unwrap_or_default(),
            })
            .collect()
    }
}

fn shown(output: &Output, launches: &[Launch]) -> String {
    let recorded: Vec<String> = launches.iter().map(|l| format!("{:?}", l.argv)).collect();
    format!(
        "exit {:?}\n--- stdout ---\n{}\n--- stderr ---\n{}\n--- agent launches ---\n{}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
        recorded.join("\n")
    )
}

/// The launch lines of the `Model tiers:` section of the run summary.
fn tier_lines(output: &Output) -> Vec<String> {
    let stdout = String::from_utf8_lossy(&output.stdout);
    stdout
        .lines()
        .skip_while(|line| line.trim() != "Model tiers:")
        .skip(1)
        .take_while(|line| line.starts_with("  "))
        .filter(|line| line.contains(" → "))
        .map(str::to_string)
        .collect()
}

/// The launch whose prompt has `word`.
fn step<'a>(launches: &'a [Launch], word: &str, output: &Output) -> &'a Launch {
    let found: Vec<&Launch> = launches.iter().filter(|l| l.is_step(word)).collect();
    assert_eq!(
        found.len(),
        1,
        "exactly one launch is the step with `{word}`:\n{}",
        shown(output, launches)
    );
    found[0]
}

// -------------------------------------------------------------------------
// Through the runner
// -------------------------------------------------------------------------

#[test]
fn an_inherited_default_model_leaves_each_step_on_its_tiers_model() {
    let f = RunnerFixture::new();
    let (launches, output) = f.run(&[("AMPLIHACK_DEFAULT_MODEL", INHERITED_MODEL)]);
    let fast = step(&launches, FAST_STEP_WORD, &output);
    let strong = step(&launches, STRONG_STEP_WORD, &output);
    assert_eq!(
        fast.model(),
        Some(FAST_MODEL),
        "the `fast` step runs on its tier's model:\n{}",
        shown(&output, &launches)
    );
    assert_eq!(
        strong.model(),
        Some(STRONG_MODEL),
        "the `strong` step runs on its tier's model:\n{}",
        shown(&output, &launches)
    );
    let lines = tier_lines(&output);
    assert_eq!(lines.len(), 2, "{}", shown(&output, &launches));
    for line in &lines {
        assert!(
            !line.contains(ModelSetBy::DefaultModelEnv.summary_text()),
            "no setting chose these models: {line}"
        );
    }
}

#[test]
fn a_forced_model_says_on_each_summary_line_which_setting_forced_it() {
    let f = RunnerFixture::new();
    let (launches, output) = f.run(&[("AMPLIHACK_FORCE_MODEL", INHERITED_MODEL)]);
    for launch in &launches {
        assert_eq!(
            launch.model(),
            Some(INHERITED_MODEL),
            "AMPLIHACK_FORCE_MODEL pins every step:\n{}",
            shown(&output, &launches)
        );
    }
    let lines = tier_lines(&output);
    assert_eq!(
        lines.len(),
        2,
        "one summary line per launch:\n{}",
        shown(&output, &launches)
    );
    for line in &lines {
        assert!(
            line.contains(ModelSetBy::ForceEnv.summary_text()),
            "the line says which setting replaced the tier's model: {line}\n{}",
            shown(&output, &launches)
        );
    }
}

// -------------------------------------------------------------------------
// A recipe step where no tier chooses the model
// -------------------------------------------------------------------------

/// `amplihack claude` with `passthrough`, as the runner starts a step: with
/// the run's id and run directory, and `default_model` inherited.
fn step_launch(
    f: &tier_harness::Fixture,
    passthrough: &[&str],
    default_model: &str,
) -> tier_harness::Launch {
    let mut command = f.launch("claude", passthrough);
    for name in MODEL_VARS {
        command.env_remove(name);
    }
    command
        .env("AMPLIHACK_RECIPE_RUN_ID", RUN_ID)
        .env("AMPLIHACK_RUN_DIR", &f.run_dir)
        .env("AMPLIHACK_DEFAULT_MODEL", default_model);
    f.finish(&mut command)
}

#[test]
fn a_recipe_step_whose_tier_falls_back_runs_on_the_built_in_default() {
    let f = tier_harness::Fixture::new();
    f.write_override("version = 1\n\n[claude.strong]\n");
    let launch = step_launch(&f, &["--model", "strong", "-p"], INHERITED_MODEL);
    assert_eq!(
        launch.model(),
        Some(BUILT_IN_DEFAULT),
        "argv: {:?}\nstderr:\n{}",
        launch.argv,
        launch.stderr()
    );
}

#[test]
fn a_recipe_step_with_no_tier_runs_on_the_built_in_default() {
    let f = tier_harness::Fixture::new();
    for inherited in [INHERITED_MODEL, "   "] {
        let launch = step_launch(&f, &["-p", "go"], inherited);
        assert_eq!(
            launch.model(),
            Some(BUILT_IN_DEFAULT),
            "with `{inherited}` inherited. argv: {:?}\nstderr:\n{}",
            launch.argv,
            launch.stderr()
        );
    }
}

#[test]
fn the_record_of_a_recipe_step_shows_no_setting_for_an_inherited_default() {
    let f = tier_harness::Fixture::new();
    let launch = step_launch(&f, &["--model", "fast", "-p"], INHERITED_MODEL);
    assert_eq!(launch.model(), Some(FAST_MODEL), "argv: {:?}", launch.argv);
    let records = record_lines(&f.run_dir);
    assert_eq!(records.len(), 1, "one tiered launch, one line: {records:?}");
    assert_eq!(records[0]["model_set_by"], serde_json::Value::Null);
    assert_eq!(records[0]["effective_model"], serde_json::json!(FAST_MODEL));
}

fn record_lines(run_dir: &Path) -> Vec<serde_json::Value> {
    fs::read_to_string(run_dir.join("model-tiers.jsonl"))
        .unwrap_or_default()
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).expect("a record line is JSON"))
        .collect()
}
