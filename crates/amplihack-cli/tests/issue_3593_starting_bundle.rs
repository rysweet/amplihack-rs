//! An ordinary run retains its bundle across publication, with runtime data
//! outside the release. The FIFO pauses an actual waiting-record writer.

#![cfg(target_os = "linux")]

use crate::support::amplihack_bin::amplihack_bin;
use crate::support::exec_stub::write_executable;
use crate::support::fifo_release;
use crate::support::recipe_guide::{GuideFixture, private_dir, private_file, show};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const RUN: &str = r#"name: bundle-transition
version: 1.0.0
description: retain a bundle while its published link changes
steps:
  - id: hold
    type: bash
    command: |
      set -eu
      printf '%s' "$AMPLIHACK_RUN_DIR" > "$AMPLIHACK_TRANSITION_RECORDS/run-dir"
      printf '%s' "$AMPLIHACK_BUNDLE_ROOT" > "$AMPLIHACK_TRANSITION_RECORDS/selected"
      AMPLIHACK_BIN="$AMPLIHACK_TRANSITION_WAIT" bash "$AMPLIHACK_BUNDLE_ROOT/amplifier-bundle/tools/autodrive_goal_turn.sh" wait-owner "$AMPLIHACK_TRANSITION_TURN"
  - id: direct
    type: bash
    command: bash "$AMPLIHACK_BUNDLE_ROOT/amplifier-bundle/tools/helper-first.sh" direct
  - id: nested
    type: recipe
    recipe: nested-first
  - id: cli-child
    type: bash
    command: amplihack recipe run leaf-first -w . --no-detach
  - id: agent
    type: agent
    agent: amplihack:core:builder
    prompt: record the selected bundle
"#;

const AGENT: &str = r#"#!/bin/sh
if [ "$1" = --version ]; then echo '2.1.319 (Claude Code)'; exit 0; fi
cat > /dev/null
printf '%s' "$AMPLIHACK_BUNDLE_ROOT" > "$AMPLIHACK_TRANSITION_RECORDS/agent-bundle"
printf '%s' "${AMPLIHACK_HOME-unset}" > "$AMPLIHACK_TRANSITION_RECORDS/agent-runtime"
echo done
"#;

// The real turn helper writes waiting.json before invoking this wrapper.
// Once released, the real guidance command consumes the queued entry.
const WAIT: &str = r#"#!/bin/sh
read _ < "$AMPLIHACK_TRANSITION_FIFO"
exec "$AMPLIHACK_TRANSITION_BINARY" "$@"
"#;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn publish(link: &Path, target: &Path) {
    let staged = link.with_extension("new");
    std::os::unix::fs::symlink(target, &staged).unwrap();
    fs::rename(staged, link).unwrap();
}

struct Fixture {
    f: GuideFixture,
    first: PathBuf,
    second: PathBuf,
    project: PathBuf,
    fifo: PathBuf,
    turn: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let f = GuideFixture::new();
        let project = f.root.join("project");
        crate::support::git_fixture::init_with_commit(&project);
        let first = f.home.join(".amplihack/releases/first");
        let second = f.home.join(".amplihack/releases/second");
        let published = f.home.join(".amplihack/amplifier-bundle");
        private_dir(&first);
        fs::rename(&published, first.join("amplifier-bundle")).unwrap();
        publish(&published, &first.join("amplifier-bundle"));
        let turn = f.root.join("turns/001");
        private_file(&turn.join("reading.json"), "{\"guidance_newest\":\"\"}");
        private_file(
            &turn.join("decision.json"),
            r#"{"action":"wait-owner","args":{"owner":"operator","question":"Continue?"}}"#,
        );
        let fifo = f.root.join("release.fifo");
        fifo_release::mkfifo(&fifo);
        write_executable(&f.tools.join("wait-wrapper"), WAIT, 0o700);
        write_executable(&f.tools.join("claude"), AGENT, 0o700);
        private_file(
            &f.home
                .join(".amplihack/.claude/agents/amplihack/core/builder.md"),
            "---\nname: builder\ndescription: fixture\n---\nRecord the bundle.\n",
        );
        let fixture = Self {
            f,
            first,
            second,
            project,
            fifo,
            turn,
        };
        fixture.stage(&fixture.first, "first");
        fixture.stage(&fixture.second, "second");
        fixture
    }

    fn stage(&self, release: &Path, tag: &str) {
        let bundle = release.join("amplifier-bundle");
        private_file(&release.join(".complete"), "");
        private_file(&bundle.join("assets/value"), tag);
        // The second release renames both the helper and the nested recipes.
        private_file(
            &bundle.join(format!("tools/helper-{tag}.sh")),
            format!(
                r#"set -eu
printf '%s' '{tag}' > "$AMPLIHACK_TRANSITION_RECORDS/$1.helper"
asset=$(amplihack resolve-bundle-asset amplifier-bundle/assets/value)
cat "$asset" > "$AMPLIHACK_TRANSITION_RECORDS/$1.asset"
printf '%s' "$AMPLIHACK_BUNDLE_ROOT" > "$AMPLIHACK_TRANSITION_RECORDS/$1.bundle"
"#
            ),
        );
        for (name, kind) in [("nested", "nested"), ("leaf", "cli-child")] {
            private_file(
                &bundle.join(format!("recipes/{name}-{tag}.yaml")),
                format!(
                    r#"name: {name}-{tag}
version: 1.0.0
steps:
  - id: record
    type: bash
    command: bash "$AMPLIHACK_BUNDLE_ROOT/amplifier-bundle/tools/helper-{tag}.sh" {kind}
"#
                ),
            );
        }
        let recipe = if tag == "first" {
            RUN.to_owned()
        } else {
            // A new independent run has no pause and uses only new names.
            let steps = RUN[RUN.find("  - id: direct").unwrap()..].replace("first", "second");
            format!("name: bundle-transition\nversion: 1.0.0\nsteps:\n{steps}")
        };
        private_file(&bundle.join("recipes/bundle-transition.yaml"), recipe);
        for name in ["autodrive_goal_turn.sh", "autodrive_goal_lib.sh"] {
            let source = repo_root().join("amplifier-bundle/tools").join(name);
            private_file(&bundle.join("tools").join(name), fs::read(source).unwrap());
        }
    }

    fn command(&self, detached: bool) -> Command {
        let runner = crate::pinned_runner::pinned_runner(&repo_root());
        let mut command = self.f.amplihack(&["recipe", "run", "bundle-transition"]);
        command
            .arg("-w")
            .arg(&self.project)
            .arg(if detached { "--detach" } else { "--no-detach" })
            .current_dir(&self.project)
            .env_remove("AMPLIHACK_HOME")
            .env_remove("CODEX_HOME")
            .env("AMPLIHACK_WORK_ROOT", &self.f.alt_work)
            .env("AMPLIHACK_WORK_ROOT_EXPLICIT", "1")
            .env("RECIPE_RUNNER_RS_PATH", runner)
            .env("AMPLIHACK_AGENT_BINARY", "claude")
            .env("AMPLIHACK_TRANSITION_RECORDS", &self.f.records)
            .env("AMPLIHACK_TRANSITION_BINARY", amplihack_bin())
            .env("AMPLIHACK_TRANSITION_FIFO", &self.fifo)
            .env(
                "AMPLIHACK_TRANSITION_WAIT",
                self.f.tools.join("wait-wrapper"),
            )
            .env("AMPLIHACK_TRANSITION_TURN", &self.turn)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }

    fn record(&self, name: &str) -> String {
        fs::read_to_string(self.f.records.join(name)).unwrap()
    }

    fn assert_release(&self, root: &Path, tag: &str) {
        for step in ["direct", "nested", "cli-child"] {
            assert_eq!(self.record(&format!("{step}.helper")), tag);
            assert_eq!(self.record(&format!("{step}.asset")), tag);
            assert_eq!(PathBuf::from(self.record(&format!("{step}.bundle"))), root);
        }
        assert_eq!(PathBuf::from(self.record("agent-bundle")), root);
        assert_eq!(
            PathBuf::from(self.record("agent-runtime")),
            self.f.home.join(".amplihack")
        );
        for release in [&self.first, &self.second] {
            for name in ["work", "runs", "guidance", "waiting.json"] {
                assert!(!release.join(name).exists());
            }
        }
    }
}

#[test]
fn ordinary_run_and_descendants_keep_bundle_while_runtime_records_stay_in_work_root() {
    let t = Fixture::new();
    let mut live = fifo_release::start(t.command(false), &t.fifo, "ordinary recipe run");
    let run_dir = PathBuf::from(t.record("run-dir"));
    assert_eq!(run_dir.parent().unwrap(), t.f.alt_work.join("runs"));
    assert!(run_dir.join("run.json").is_file());
    let waiting: Value =
        serde_json::from_slice(&fs::read(run_dir.join("waiting.json")).unwrap()).unwrap();
    assert_eq!(waiting["kind"], "waiting");
    assert_eq!(waiting["turn"], "001");
    assert_eq!(PathBuf::from(t.record("selected")), t.first);

    publish(
        &t.f.home.join(".amplihack/amplifier-bundle"),
        &t.second.join("amplifier-bundle"),
    );
    let mut guide = t.f.amplihack(&["recipe", "guide"]);
    guide
        .arg(run_dir.file_name().unwrap())
        .arg("-")
        .env_remove("AMPLIHACK_HOME")
        .env_remove("CODEX_HOME")
        .env("AMPLIHACK_WORK_ROOT", &t.f.alt_work);
    let guided = t.f.run_with_stdin(guide, Some(b"Continue.\n"));
    assert!(guided.status.success(), "{}", show(&guided));
    assert!(
        fs::read_dir(run_dir.join("guidance"))
            .unwrap()
            .any(|entry| entry
                .unwrap()
                .path()
                .extension()
                .is_some_and(|ext| ext == "md"))
    );

    let output = live.finish();
    assert!(output.status.success(), "{}", show(&output));
    t.assert_release(&t.first, "first");
    assert!(!run_dir.join("waiting.json").exists());
    let report: Value =
        serde_json::from_slice(&fs::read(run_dir.join("run.json")).unwrap()).unwrap();
    assert_eq!(report["outcome"], "success");

    let output = t.command(false).output().unwrap();
    assert!(output.status.success(), "{}", show(&output));
    t.assert_release(&t.second, "second");
}

#[test]
fn detached_child_uses_launch_selection_after_publication_changes() {
    let t = Fixture::new();
    let steps = &RUN[RUN.find("  - id: direct").unwrap()..];
    private_file(
        &t.first
            .join("amplifier-bundle/recipes/bundle-transition.yaml"),
        format!("name: bundle-transition\nversion: 1.0.0\nsteps:\n{steps}"),
    );
    // Run the real detached-child entry point synchronously. The stand-in
    // server publishes the new bundle before starting it and drops the
    // launching shell's selection. Only the launch spec can preserve it.
    write_executable(
        &t.f.tools.join("tmux"),
        r#"#!/bin/sh
set -eu
case "$1" in
  -V) exit 0 ;;
  has-session) exit 1 ;;
  new-session)
    while [ "$1" != -- ]; do shift; done
    shift
    ln -s "$AMPLIHACK_TRANSITION_NEW_BUNDLE" "$AMPLIHACK_TRANSITION_PUBLISHED.new"
    mv -Tf "$AMPLIHACK_TRANSITION_PUBLISHED.new" "$AMPLIHACK_TRANSITION_PUBLISHED"
    unset AMPLIHACK_BUNDLE_ROOT AMPLIHACK_HOME
    exec "$@"
    ;;
  *) exit 1 ;;
esac
"#,
        0o700,
    );
    for inherited in [false, true] {
        let mut command = t.command(true);
        command
            .env(
                "AMPLIHACK_TRANSITION_NEW_BUNDLE",
                t.second.join("amplifier-bundle"),
            )
            .env(
                "AMPLIHACK_TRANSITION_PUBLISHED",
                t.f.home.join(".amplihack/amplifier-bundle"),
            );
        if inherited {
            command.env("AMPLIHACK_BUNDLE_ROOT", &t.first);
        }
        let output = command.output().unwrap();
        assert!(output.status.success(), "{}", show(&output));
        t.assert_release(&t.first, "first");
    }
}
