//! #3580: installing a release does not change what a recipe run already in
//! flight uses.
//!
//! Each case is `amplihack recipe run <recipe> -w <project> --no-detach`
//! through the runner built at the pinned revision and the real `amplihack`
//! binary, in a private `HOME`. `AMPLIHACK_HOME` and `CODEX_HOME` are unset,
//! so the amplihack home is the fixture's `$HOME/.amplihack`. Nothing is
//! installed.
//!
//! - A run started on release A, with an extra hooks file, is paused in a
//!   shell step. Release B is then published: the `amplihack` link on `PATH`
//!   is switched to B and the install stamp is set above A. The run's agent
//!   step and its next shell step still start through A. Release B is a
//!   stub that records each start, so the record shows which release ran.
//! - A turn whose bundle has its own required-asset list, and lacks a file
//!   the checking binary's compiled list has, starts.
//! - A turn whose bundle lacks a file of the list that applies to it does
//!   not start, and the run reports the class and the signal of that cause.
//!
//! The run is paused on a FIFO, so there is no sleep, poll or timer. The
//! assertions compare paths, exit status, records and JSON fields. None
//! compares the wording of a message.

#![cfg(unix)]

use crate::support::amplihack_bin::amplihack_bin;
use crate::support::exec_stub::{copy_executable, write_executable};
use crate::support::fifo_release;
use crate::support::recipe_guide::{BINARY_VERSION, GuideFixture, private_dir, private_file, show};
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

/// A shell step that pauses, an agent step, and a shell step that starts
/// `amplihack` by name.
const RUN: &str = r#"name: "issue-3580-run"
description: "a pause, an agent step and a shell step that starts amplihack by name"
version: "1.0.0"
steps:
  - id: "hold"
    type: "bash"
    command: |
      set -eu
      printf '%s' "${AMPLIHACK_BIN:-}" > "$AMPLIHACK_3580_RECORD_DIR/run-binary"
      read _ < "$AMPLIHACK_3580_FIFO"
  - id: "agent"
    type: "agent"
    agent: "amplihack:core:builder"
    prompt: "do the step"
  - id: "by-name"
    type: "bash"
    command: |
      set -eu
      amplihack --version > "$AMPLIHACK_3580_RECORD_DIR/by-name.out"
      : > "$AMPLIHACK_3580_RECORD_DIR/by-name.done"
"#;

/// One turn of a drive: a shell step that records that it ran.
const TURN: &str = r#"name: "autodrive-goal-turn"
description: "one turn that records that it started"
version: "1.0.0"
steps:
  - id: "turn"
    type: "bash"
    command: |
      set -eu
      : > "$AMPLIHACK_3580_RECORD_DIR/turn-started"
"#;

const AGENT_MD: &str = "---\nname: builder\ndescription: a fixture agent\n---\n\nDo the step.\n";

/// The agent CLI. It answers the launcher's `--version` probe. Otherwise it
/// records its arguments and exits 0.
const AGENT_STUB: &str = r#"#!/bin/sh
if [ "$1" = "--version" ]; then
  echo '2.1.319 (Claude Code)'
  exit 0
fi
printf '%s\0' "$@" > "$AMPLIHACK_3580_RECORD_DIR/agent.argv"
cat > /dev/null
echo 'stub-ok'
exit 0
"#;

/// Release B's `amplihack`: it records that it was started and fails.
const RELEASE_B: &str = r#"#!/bin/sh
printf '%s\n' "$*" >> "$AMPLIHACK_3580_RECORD_DIR/release-b-started"
exit 1
"#;

const HOOKS: &str = "#!/bin/sh\nexit 0\n";

/// A file of the checking binary's compiled list.
const COMPILED_LIST_ASSET: &str = "tools/workflow_worktree_lock.sh";
const LIST_FILE: &str = "skills/auto-drive-to-merge/required-assets.txt";

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("the repo root is two levels above the crate manifest")
        .to_path_buf()
}

struct Fixture {
    guide: GuideFixture,
    records: PathBuf,
    project: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let guide = GuideFixture::new();
        let records = guide.root.join("records-3580");
        private_dir(&records);
        let project = guide.root.join("project");
        crate::support::git_fixture::init_with_commit(&project);
        Self {
            guide,
            records,
            project,
        }
    }

    /// `<bin> recipe run <recipe> -w <project> --no-detach` with the pinned
    /// runner, and `AMPLIHACK_HOME` and `CODEX_HOME` unset.
    fn recipe_run(&self, bin: &Path, recipe: &Path) -> Command {
        let runner = crate::pinned_runner::pinned_runner(&repo_root());
        let mut c = self.guide.amplihack_at(bin, &["recipe", "run"]);
        c.arg(recipe)
            .arg("-w")
            .arg(&self.project)
            .arg("--no-detach")
            .current_dir(&self.project)
            .env_remove("AMPLIHACK_HOME")
            .env_remove("CODEX_HOME")
            // The fixture clears the environment; these removals keep a run
            // id or binary of the session running the tests from making the
            // run under test read as nested, if the kept list ever changes.
            .env_remove("AMPLIHACK_RECIPE_RUN_ID")
            .env_remove("AMPLIHACK_BIN")
            .env("RECIPE_RUNNER_RS_PATH", &runner)
            // `AMPLIHACK_*` names pass the runner's bound on a step's
            // environment, so the steps and the stubs read this one.
            .env("AMPLIHACK_3580_RECORD_DIR", &self.records)
            .stdin(Stdio::null());
        c
    }

    fn recorded(&self, name: &str) -> bool {
        self.records.join(name).exists()
    }

    fn bundle(&self) -> PathBuf {
        self.guide.home.join(".amplihack/amplifier-bundle")
    }

    /// Writes the turn recipe and, with `list`, the bundle's own
    /// required-asset list with those entries.
    fn stage_turn_bundle(&self, list: Option<&[&str]>) -> PathBuf {
        let recipe = self.bundle().join("recipes/autodrive-goal-turn.yaml");
        private_file(&recipe, TURN);
        if let Some(entries) = list {
            let file = self.bundle().join(LIST_FILE);
            private_dir(file.parent().unwrap());
            private_file(&file, entries.join("\n") + "\n");
        }
        recipe
    }

    fn run_turn(&self, recipe: &Path) -> Output {
        let c = self.recipe_run(&amplihack_bin(), recipe);
        self.guide.run_with_stdin(c, None)
    }
}

/// The runner's failure-class marker on standard error.
fn failure_marker(output: &Output) -> Value {
    let stderr = String::from_utf8_lossy(&output.stderr);
    let line = stderr
        .lines()
        .find_map(|l| l.strip_prefix("amplihack.recipe.failure_class "))
        .unwrap_or_else(|| panic!("no failure-class marker: {}", show(output)));
    serde_json::from_str(line).unwrap_or_else(|e| panic!("{e}: {line}"))
}

/// Switches the link at `link` to `target` with one rename, as an install
/// switches a published path.
fn publish(link: &Path, target: &Path) {
    let staged = link.with_extension("new");
    let _ = fs::remove_file(&staged);
    std::os::unix::fs::symlink(target, &staged).unwrap();
    fs::rename(&staged, link).unwrap();
}

#[test]
fn a_run_started_on_release_a_with_extra_hooks_keeps_release_a_after_release_b_is_installed() {
    let f = Fixture::new();
    let guide = &f.guide;

    // Release A: a copy of this binary in a release folder of its own, with a
    // hooks binary beside it, published by a link on PATH.
    let release_a = guide.root.join("releases/a/bin");
    private_dir(&release_a);
    let binary_a = release_a.join("amplihack");
    copy_executable(&amplihack_bin(), &binary_a);
    write_executable(&release_a.join("amplihack-hooks"), HOOKS, 0o700);
    let installed_hooks = guide.home.join(".local/bin/amplihack-hooks");
    private_dir(installed_hooks.parent().unwrap());
    write_executable(&installed_hooks, HOOKS, 0o700);
    let published = guide.tools.join("amplihack");
    publish(&published, &binary_a);

    // Release B, staged and not yet published.
    let release_b = guide.root.join("releases/b/bin");
    private_dir(&release_b);
    let binary_b = release_b.join("amplihack");
    write_executable(&binary_b, RELEASE_B, 0o700);

    private_file(
        &guide
            .home
            .join(".amplihack/runtime/launch-hooks-settings.json"),
        "{\"hooks\": {}}\n",
    );
    private_file(
        &guide.claude_config.join("settings.json"),
        "{\"theme\": \"dark\"}\n",
    );
    let extra = guide.root.join("extra-hooks.json");
    let extra_group =
        json!({"matcher": "Bash", "hooks": [{"type": "command", "command": "extra-hook-3580"}]});
    private_file(
        &extra,
        json!({"hooks": {"PostToolUse": [extra_group]}}).to_string(),
    );
    private_file(
        &guide
            .home
            .join(".amplihack/.claude/agents/amplihack/core/builder.md"),
        AGENT_MD,
    );
    let agent = guide.root.join("agent-3580/claude");
    private_dir(agent.parent().unwrap());
    write_executable(&agent, AGENT_STUB, 0o700);
    let recipe = guide.root.join("issue-3580-run.yaml");
    private_file(&recipe, RUN);
    let fifo = f.records.join("release.fifo");
    fifo_release::mkfifo(&fifo);

    // The run starts through the published link, as a user's shell starts it.
    let mut c = f.recipe_run(&published, &recipe);
    c.env("AMPLIHACK_AGENT_BINARY", "claude")
        .env("AMPLIHACK_CLAUDE_BINARY_PATH", &agent)
        .env("AMPLIHACK_EXTRA_HOOKS_FILE", &extra)
        .env("AMPLIHACK_3580_FIFO", &fifo)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut live = fifo_release::start(c, &fifo, "amplihack recipe run");

    // The run is paused in its first step. Release B is installed now.
    publish(&published, &binary_b);
    let major: u64 = BINARY_VERSION.split('.').next().unwrap().parse().unwrap();
    private_file(
        &guide.home.join(".amplihack/.installed-version"),
        format!("{}.0.0\n", major + 1),
    );
    assert_eq!(
        fs::canonicalize(&published).unwrap(),
        fs::canonicalize(&binary_b).unwrap()
    );

    let run = live.finish();
    assert!(run.status.success(), "{}", fifo_release::describe(&run));

    // The run recorded release A's own file, not the published link.
    let recorded = PathBuf::from(fs::read_to_string(f.records.join("run-binary")).unwrap());
    assert_eq!(recorded, fs::canonicalize(&binary_a).unwrap());
    // The agent step started, with the settings file that holds the extra hooks.
    let argv = fs::read(f.records.join("agent.argv"))
        .unwrap_or_else(|e| panic!("the agent step did not start: {e}"));
    assert!(
        argv.split(|b| *b == 0)
            .any(|a| a == b"--settings" || a.starts_with(b"--settings=")),
        "{}",
        String::from_utf8_lossy(&argv)
    );
    // The shell step that starts `amplihack` by name ran, and release B was
    // never started by any step.
    assert!(f.recorded("by-name.done"));
    assert!(
        !f.recorded("release-b-started"),
        "release B was started by the run: {}",
        fs::read_to_string(f.records.join("release-b-started")).unwrap_or_default()
    );
}

/// The drive's bundle is release A's: it has its own list and lacks a file
/// the checking binary's compiled list has. The binary under test is release
/// B, and B is installed: a second release folder is published and the
/// install stamp is B's version.
#[test]
fn a_drive_pinned_to_an_older_bundle_starts_its_next_turn_after_release_b_is_installed() {
    let f = Fixture::new();
    let recipe = f.stage_turn_bundle(Some(&["recipes/autodrive-goal-turn.yaml"]));
    assert!(!f.bundle().join(COMPILED_LIST_ASSET).exists());

    // Release B is installed: its files are published in a release folder of
    // their own, and the stamp names B, the binary under test.
    let release_b = f.guide.home.join(".amplihack/releases/b");
    private_dir(&release_b.join("amplifier-bundle/tools"));
    private_file(
        &release_b.join("amplifier-bundle").join(COMPILED_LIST_ASSET),
        "#!/bin/sh\n",
    );
    private_file(&release_b.join(".complete"), "");
    private_file(
        &f.guide.home.join(".amplihack/.installed-version"),
        format!("{BINARY_VERSION}\n"),
    );

    let output = f.run_turn(&recipe);

    assert!(output.status.success(), "{}", show(&output));
    assert!(f.recorded("turn-started"), "{}", show(&output));
}

#[test]
fn a_turn_whose_bundle_lacks_a_file_of_its_own_list_reports_that_cause() {
    let f = Fixture::new();
    let recipe = f.stage_turn_bundle(Some(&[
        "recipes/autodrive-goal-turn.yaml",
        "tools/not-in-this-bundle.sh",
    ]));

    let output = f.run_turn(&recipe);

    assert!(!output.status.success(), "{}", show(&output));
    assert!(!f.recorded("turn-started"), "{}", show(&output));
    let marker = failure_marker(&output);
    assert_eq!(marker["class"], "environmental", "{marker}");
    assert_eq!(marker["signal"], "missing bundle asset", "{marker}");
    assert_eq!(marker["retryable"], false, "{marker}");
}

#[test]
fn a_turn_whose_bundle_has_no_list_and_lacks_a_compiled_list_file_reports_that_cause() {
    let f = Fixture::new();
    let recipe = f.stage_turn_bundle(None);
    assert!(!f.bundle().join(LIST_FILE).exists());

    let output = f.run_turn(&recipe);

    assert!(!output.status.success(), "{}", show(&output));
    assert!(!f.recorded("turn-started"), "{}", show(&output));
    let marker = failure_marker(&output);
    assert_eq!(marker["class"], "environmental", "{marker}");
    assert_eq!(marker["signal"], "missing bundle asset", "{marker}");
}
