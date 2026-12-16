//! An ordinary run retains its bundle across publication, with runtime data
//! outside the release. The FIFO pauses an actual waiting-record writer.

#![cfg(target_os = "linux")]

use crate::support::amplihack_bin::amplihack_bin;
use crate::support::exec_stub::{copy_executable, write_executable};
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
      # A run without its saved inputs cannot pause (#3931): the turn blocks.
      rm -f -- "$AMPLIHACK_RUN_DIR/resume-context.json"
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
  - id: trusted-child
    type: bash
    command: amplihack recipe run autodrive-goal-turn -w . --no-detach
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
        private_file(
            &bundle.join("tools/workflow_stage_changes.sh"),
            format!("AMPLIHACK_TRANSITION_STAGE_RELEASE='{tag}'\n"),
        );
        private_file(
            &bundle.join("skills/auto-drive-to-merge/required-assets.txt"),
            "recipes/autodrive-goal-turn.yaml\ntools/workflow_stage_changes.sh\n",
        );
        private_file(
            &bundle.join("recipes/autodrive-goal-turn.yaml"),
            format!(
                r#"name: autodrive-goal-turn
version: 1.0.0
context: {{}}
steps:
  - id: trusted-record
    type: bash
    command: |
      bash "$AMPLIHACK_BUNDLE_ROOT/amplifier-bundle/tools/helper-{tag}.sh" trusted-child
      printf '%s' "$WORKFLOW_STAGE_CHANGES_HELPER" > "$AMPLIHACK_TRANSITION_RECORDS/trusted-pin"
"#
            ),
        );
        // The second release renames both the helper and the nested recipes.
        private_file(
            &bundle.join(format!("tools/helper-{tag}.sh")),
            format!(
                r#"set -eu
. "$WORKFLOW_STAGE_CHANGES_HELPER"
printf '%s' "$AMPLIHACK_TRANSITION_STAGE_RELEASE" > "$AMPLIHACK_TRANSITION_RECORDS/$1.stage"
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
        for name in [
            "autodrive_goal_turn.sh",
            "autodrive_goal_lib.sh",
            "autodrive_goal_pause.sh",
        ] {
            let source = repo_root().join("amplifier-bundle/tools").join(name);
            private_file(&bundle.join("tools").join(name), fs::read(source).unwrap());
        }
    }

    fn command(&self, detached: bool) -> Command {
        self.command_for("bundle-transition", detached)
    }

    fn command_for(&self, recipe: &str, detached: bool) -> Command {
        self.command_at(&amplihack_bin(), recipe, detached)
    }

    fn command_at(&self, bin: &Path, recipe: &str, detached: bool) -> Command {
        let runner = crate::pinned_runner::pinned_runner(&repo_root());
        let mut command = self.f.amplihack_at(bin, &["recipe", "run", recipe]);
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
            assert_eq!(self.record(&format!("{step}.stage")), tag);
            assert_eq!(PathBuf::from(self.record(&format!("{step}.bundle"))), root);
        }
        assert_eq!(self.record("trusted-child.stage"), tag);
        assert_eq!(self.record("trusted-child.helper"), tag);
        assert_eq!(self.record("trusted-child.asset"), tag);
        let trusted_root = PathBuf::from(self.record("trusted-child.bundle"));
        assert!(trusted_root.starts_with(self.f.alt_work.join("runs")));
        assert_eq!(
            PathBuf::from(self.record("trusted-pin")),
            trusted_root.join("amplifier-bundle/tools/workflow_stage_changes.sh")
        );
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
    check_ordinary_transition(false);
}

#[test]
fn absolute_published_entry_and_descendants_keep_the_starting_release() {
    check_ordinary_transition(true);
}

fn check_ordinary_transition(absolute: bool) {
    let t = Fixture::new();
    let entry = if absolute {
        t.f.home
            .join(".amplihack/amplifier-bundle/recipes/bundle-transition.yaml")
    } else {
        PathBuf::from("bundle-transition")
    };
    let command = || t.command_for(entry.to_str().unwrap(), false);
    let mut live = fifo_release::start(command(), &t.fifo, "ordinary recipe run");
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

    let output = command().output().unwrap();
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
    "$@" >&2
    sh -c 'echo $$'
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
        command.env(
            "WORKFLOW_STAGE_CHANGES_HELPER",
            t.second
                .join("amplifier-bundle/tools/workflow_stage_changes.sh"),
        );
        let output = command.output().unwrap();
        assert!(output.status.success(), "{}", show(&output));
        t.assert_release(&t.first, "first");
    }
}

#[test]
fn bare_custom_names_remain_discoverable_with_an_installed_framework() {
    let t = Fixture::new();
    private_file(
        &t.f.home.join(".amplihack/.claude/recipes/leaf-first.yaml"),
        "name: leaf-first\nversion: 1.0.0\nsteps:\n  - id: shadow\n    type: bash\n    command: exit 42\n",
    );
    let output = t
        .command_for("leaf-first", false)
        .env("AMPLIHACK_BUNDLE_ROOT", &t.first)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "the selected framework wins a name collision: {}",
        show(&output)
    );
    assert_eq!(t.record("cli-child.asset"), "first");
    for (directory, independent_root) in [
        (t.f.home.join(".amplihack/.claude/recipes"), t.first.clone()),
        (t.project.join(".claude/recipes"), t.first.clone()),
        (
            t.project.join("src/amplihack/amplifier-bundle/recipes"),
            t.project.join("src/amplihack"),
        ),
        (
            t.project.join("amplifier-bundle/recipes"),
            t.project.clone(),
        ),
    ] {
        private_file(
            &directory.join("custom.yaml"),
            "name: custom\nversion: 1.0.0\nsteps:\n  - id: custom\n    type: bash\n    command: |\n      printf '%s' custom > \"$AMPLIHACK_TRANSITION_RECORDS/custom\"\n      printf '%s' \"$AMPLIHACK_BUNDLE_ROOT\" > \"$AMPLIHACK_TRANSITION_RECORDS/custom-bundle\"\n",
        );
        for inherited in [false, true] {
            let mut custom = t.command_for("custom", false);
            if inherited {
                custom.env("AMPLIHACK_BUNDLE_ROOT", &t.first);
            }
            let output = custom.output().unwrap();
            assert!(
                output.status.success(),
                "{}: {}",
                directory.display(),
                show(&output)
            );
            assert_eq!(t.record("custom"), "custom");
            // Without inheritance a project's own bundle is the framework
            // selected by the established discovery order.
            let expected = if inherited {
                &t.first
            } else {
                &independent_root
            };
            assert_eq!(PathBuf::from(t.record("custom-bundle")), *expected);
        }
        fs::remove_file(directory.join("custom.yaml")).unwrap();
    }
}

#[test]
fn both_push_recovery_searches_use_only_the_selected_bundle() {
    let t = Fixture::new();
    let recipe: serde_yaml::Value = serde_yaml::from_slice(
        &fs::read(repo_root().join("amplifier-bundle/recipes/push-failure-recovery.yaml")).unwrap(),
    )
    .unwrap();
    let tools = t.first.join("amplifier-bundle/tools");
    let other = t.second.join("amplifier-bundle/tools");
    for name in ["worktree_setup_path.sh", "verify_pushed_ref.sh"] {
        private_file(&tools.join(name), "# selected helper\n");
        private_file(&other.join(name), "# other helper\n");
    }
    for id in ["push_recovery_snapshot", "push_recovery_result"] {
        let step = recipe["steps"]
            .as_sequence()
            .unwrap()
            .iter()
            .find(|step| step["id"].as_str() == Some(id))
            .unwrap();
        let command = step["command"].as_str().unwrap();
        // Execute the actual lookup code from each gate without doing a push.
        let start = command.find("TOOL_DIRS=()").unwrap();
        let end = command[start..].find("\nWT_TOOL=").unwrap() + start;
        let lookup = &command[start..end];
        for missing in [false, true] {
            if missing {
                fs::remove_file(tools.join("verify_pushed_ref.sh")).unwrap();
            }
            let output = Command::new("bash")
                .args(["-c", &format!("set -eu\n{lookup}\nfind_tool worktree_setup_path.sh\nprintf '\\n'\nfind_tool verify_pushed_ref.sh")])
                .env_clear()
                .env("AMPLIHACK_BUNDLE_ROOT", &t.first)
                .env("AMPLIHACK_HOME", &t.second)
                .env("REPO_PATH", &t.second)
                .env("HOME", &t.f.home)
                .env("WORKFLOW_RUNTIME_ARTIFACT_HELPER", other.join("runtime_artifact.sh"))
                .output().unwrap();
            let expected = if missing {
                format!("{}\n", tools.join("worktree_setup_path.sh").display())
            } else {
                format!(
                    "{}\n{}",
                    tools.join("worktree_setup_path.sh").display(),
                    tools.join("verify_pushed_ref.sh").display()
                )
            };
            assert_eq!(output.status.success(), !missing, "{id}: {}", show(&output));
            assert_eq!(String::from_utf8(output.stdout).unwrap(), expected);
            if missing {
                private_file(&tools.join("verify_pushed_ref.sh"), "# selected helper\n");
            }
        }
    }
}

#[test]
fn selected_bundle_without_staging_helper_drops_a_stale_pin() {
    let t = Fixture::new();
    fs::remove_file(
        t.first
            .join("amplifier-bundle/tools/workflow_stage_changes.sh"),
    )
    .unwrap();
    private_file(
        &t.first.join("amplifier-bundle/recipes/pin-missing.yaml"),
        r#"name: pin-missing
version: 1.0.0
steps:
  - id: check
    type: bash
    command: test -z "${WORKFLOW_STAGE_CHANGES_HELPER:-}"
"#,
    );
    let output = t
        .command_for("pin-missing", false)
        .env("AMPLIHACK_BUNDLE_ROOT", &t.first)
        .env(
            "WORKFLOW_STAGE_CHANGES_HELPER",
            t.second
                .join("amplifier-bundle/tools/workflow_stage_changes.sh"),
        )
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", show(&output));
}

#[test]
fn trusted_child_rejects_invalid_selected_release_instead_of_using_runtime_bundle() {
    use std::os::unix::fs::PermissionsExt;
    let t = Fixture::new();
    publish(
        &t.f.home.join(".amplihack/amplifier-bundle"),
        &t.second.join("amplifier-bundle"),
    );
    for incomplete in [true, false] {
        if incomplete {
            fs::remove_file(t.first.join(".complete")).unwrap();
        } else {
            private_file(&t.first.join(".complete"), "");
            fs::set_permissions(&t.first, fs::Permissions::from_mode(0o775)).unwrap();
        }
        let output = t
            .command_for("autodrive-goal-turn", false)
            .env("AMPLIHACK_BUNDLE_ROOT", &t.first)
            .output()
            .unwrap();
        assert!(!output.status.success(), "{}", show(&output));
        assert!(!t.f.records.join("trusted-child.bundle").exists());
    }
}

#[test]
fn recipe_run_rejects_a_published_bundle_outside_its_installation_releases() {
    let t = Fixture::new();
    private_file(
        &t.first
            .join("amplifier-bundle/recipes/confinement-probe.yaml"),
        r#"name: confinement-probe
version: 1.0.0
steps:
  - id: record
    type: bash
    command: bash "$AMPLIHACK_BUNDLE_ROOT/amplifier-bundle/tools/helper-first.sh" direct
"#,
    );
    // A complete, private bundle still cannot be published from outside
    // this installation's releases, including another installation's release.
    for outside in [
        t.f.root.join("external"),
        t.f.root.join("other/releases/first"),
    ] {
        private_dir(outside.parent().unwrap());
        fs::rename(&t.first, &outside).unwrap();
        publish(
            &t.f.home.join(".amplihack/amplifier-bundle"),
            &outside.join("amplifier-bundle"),
        );
        for recipe in ["confinement-probe", "autodrive-goal-turn"] {
            let output = t.command_for(recipe, false).output().unwrap();
            assert!(!output.status.success(), "{}", show(&output));
            for record in ["selected", "direct.bundle", "trusted-child.bundle"] {
                assert!(!t.f.records.join(record).exists());
            }
        }
        fs::rename(&outside, &t.first).unwrap();
    }
}

#[test]
fn hook_repair_evidence_keeps_selection_and_refuses_a_missing_selected_helper() {
    for missing in [false, true] {
        let t = Fixture::new();
        for (release, tag) in [(&t.first, "first"), (&t.second, "second")] {
            for name in ["loop-health-evaluator.yaml", "loop-evidence-collector.yaml"] {
                private_file(
                    &release.join("amplifier-bundle/recipes").join(name),
                    fs::read(repo_root().join("amplifier-bundle/recipes").join(name)).unwrap(),
                );
            }
            let tools = release.join("amplifier-bundle/tools");
            private_file(
                &tools.join("workflow_hook_repair.sh"),
                fs::read(repo_root().join("amplifier-bundle/tools/workflow_hook_repair.sh"))
                    .unwrap(),
            );
            private_file(
                &tools.join("autodrive_refusal.sh"),
                format!(
                    "printf '%s' '{tag}' > \"$AMPLIHACK_TRANSITION_RECORDS/recovery.helper\"\n{}",
                    fs::read_to_string(
                        repo_root().join("amplifier-bundle/tools/autodrive_refusal.sh")
                    )
                    .unwrap()
                ),
            );
        }
        if missing {
            fs::remove_file(t.first.join("amplifier-bundle/tools/autodrive_refusal.sh")).unwrap();
        }
        write_executable(
            &t.f.tools.join("claude"),
            "#!/bin/sh\nif [ \"$1\" = --version ]; then echo '2.1.319 (Claude Code)'; exit 0; fi\ncat >/dev/null\necho '{\"loop_verdict\":\"DONE\",\"not_converging\":[]}'\n",
            0o700,
        );
        private_file(
            &t.first
                .join("amplifier-bundle/recipes/bundle-transition.yaml"),
            r#"name: bundle-transition
version: 1.0.0
steps:
  - id: hold
    type: bash
    command: read _ < "$AMPLIHACK_TRANSITION_FIFO"
  - id: recovery
    type: bash
    command: |
      set -eu
      . "$AMPLIHACK_BUNDLE_ROOT/amplifier-bundle/tools/workflow_hook_repair.sh"
      hr="$AMPLIHACK_TRANSITION_RECORDS/repair"
      mkdir "$hr"
      : > "$hr/history"
      printf '%s' 'hook rejected' > "$hr/output"
      verdict=$(hook_repair_evaluate "$hr" 001 "$hr/output" amplihack "$AMPLIHACK_BUNDLE_ROOT/amplifier-bundle/recipes/loop-health-evaluator.yaml" fixture commit "$PWD" lint lint '' 1 fixed)
      printf '%s' "${verdict%%$'\t'*}" > "$AMPLIHACK_TRANSITION_RECORDS/recovery.verdict"
"#,
        );
        let mut live = fifo_release::start(t.command(false), &t.fifo, "hook repair recovery");
        publish(
            &t.f.home.join(".amplihack/amplifier-bundle"),
            &t.second.join("amplifier-bundle"),
        );
        let output = live.finish();
        assert!(output.status.success(), "{}", show(&output));
        assert_eq!(
            t.record("recovery.verdict"),
            if missing { "STUCK" } else { "DONE" },
            "{}",
            fs::read_to_string(t.f.records.join("repair/health-001.log")).unwrap()
        );
        if missing {
            assert!(!t.f.records.join("recovery.helper").exists());
        } else {
            assert_eq!(t.record("recovery.helper"), "first");
        }
    }
}

/// A binary built inside a source checkout and run for another project starts
/// on the home's published release, not on the checkout around it. With an
/// `AMPLIHACK_HOME` that has no bundle, the run selects no bundle.
#[test]
fn a_binary_inside_a_source_checkout_starts_on_the_home_release() {
    let t = Fixture::new();
    let probe = "name: which-bundle\nversion: 1.0.0\nsteps:\n  - id: record\n    type: bash\n    command: printf '%s' \"${AMPLIHACK_BUNDLE_ROOT:-none}\" > \"$AMPLIHACK_TRANSITION_RECORDS/probe\"\n";
    let checkout = t.f.root.join("checkout");
    private_dir(&checkout.join(".git"));
    private_file(
        &checkout.join("amplifier-bundle/recipes/which-bundle.yaml"),
        probe,
    );
    private_file(
        &t.first.join("amplifier-bundle/recipes/which-bundle.yaml"),
        probe,
    );
    let bin = checkout.join("target/debug/amplihack");
    private_dir(bin.parent().unwrap());
    // A hard link keeps the path the process starts from inside the checkout.
    if fs::hard_link(amplihack_bin(), &bin).is_err() {
        // A child copies it, so this process holds no write descriptor on the binary it runs.
        copy_executable(&amplihack_bin(), &bin);
    }

    let output = t.command_at(&bin, "which-bundle", false).output().unwrap();
    assert!(output.status.success(), "{}", show(&output));
    assert_eq!(PathBuf::from(t.record("probe")), t.first);

    let bare_home = t.f.root.join("bare-home");
    private_dir(&bare_home);
    let custom = t.f.root.join("which-bundle.yaml");
    private_file(&custom, probe);
    let output = t
        .command_at(&bin, custom.to_str().unwrap(), false)
        .env("AMPLIHACK_HOME", &bare_home)
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", show(&output));
    assert_eq!(t.record("probe"), "none");
}
