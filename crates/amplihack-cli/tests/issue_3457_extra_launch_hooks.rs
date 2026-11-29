//! Exercise extra launch hooks through the pinned runner and real launcher.

#![cfg(unix)]

use crate::support::amplihack_bin::amplihack_bin;
use crate::support::exec_stub::write_executable;
use crate::support::fifo_release;
use crate::support::recipe_guide::{GuideFixture, private_file, show, stderr};
use serde_json::{Value, json};
use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const SETTING: &str = "AMPLIHACK_EXTRA_HOOKS_FILE";
const START: &str = "printf '%s\\n' start >> \"$HOOK_RECORD\"";
const POST: &str = "printf '%s\\n' post >> \"$HOOK_RECORD\"";

const PARENT: &str = r#"name: "extra-hooks-parent"
description: "Run a direct and a nested agent step"
version: "1.0.0"
steps:
  - id: direct
    type: agent
    prompt: "direct-step-3457"
  - id: nested
    type: recipe
    recipe: "extra-hooks-child"
"#;

const CHILD: &str = r#"name: "extra-hooks-child"
description: "Run a nested agent step"
version: "1.0.0"
steps:
  - id: child
    type: agent
    prompt: "nested-step-3457"
"#;

// Capture what Claude receives and execute the fixture's command hooks.
// Amplihack's own hooks are inspected separately against the unset launch.
const CLAUDE: &str = r#"#!/bin/sh
set -eu
if [ "$1" = "--version" ]; then
  printf '%s\n' '2.1.319 (Claude Code)'
  exit 0
fi
rec="$AMPLIHACK_3457_RECORD_DIR/$$"
mkdir "$rec"
printf '%s\n' "${AMPLIHACK_GUIDANCE_STEP_ID:-}" > "$rec/step-id"
cat > "$rec/prompt"
printf '%s\n' "$@" >> "$rec/prompt"
prev=
for arg do
  if [ "$prev" = "--settings" ]; then cp "$arg" "$rec/settings.json"; fi
  prev=$arg
done
export HOOK_RECORD="$rec/events"
jq -r '.hooks | (.SessionStart[], .PostToolUse[]) | .hooks[] |
  .command | select(startswith("printf "))' "$rec/settings.json" > "$rec/commands"
while IFS= read -r hook; do
  sh -c "$hook"
done < "$rec/commands"
printf '%s\n' done
"#;

const CODEX: &str = r#"#!/bin/sh
set -eu
case "$1" in
  --version) printf '%s\n' 'codex-cli 0.166.0'; exit 0 ;;
  app-server|plugin) exit 2 ;;
esac
rec="$AMPLIHACK_3457_RECORD_DIR/$$"
mkdir "$rec"
cat > "$rec/prompt"
printf '%s\n' "${AMPLIHACK_GUIDANCE_STEP_ID:-}" > "$rec/step-id"
printf '%s\0' "$@" > "$rec/argv"
previous=
for arg do
  if [ "$previous" = "--output-last-message" ]; then printf 'done\n' > "$arg"; fi
  previous=$arg
done
printf '%s\n' done
"#;

struct Fixture {
    guide: GuideFixture,
    source: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let guide = GuideFixture::new();
        write_executable(&guide.tools.join("claude"), CLAUDE, 0o700);
        let source = guide.root.join("extra-settings.json");
        Self { guide, source }
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = self.guide.amplihack(args);
        command
            .env("AMPLIHACK_3457_RECORD_DIR", &self.guide.records)
            .env(
                "AMPLIHACK_AMPLIHACK_HOOKS_BINARY_PATH",
                amplihack_bin().with_file_name("amplihack-hooks"),
            );
        command
    }

    fn launch(&self, source: &Path) -> Output {
        let mut command = self.command(&["claude", "-p", "direct"]);
        command.env(SETTING, source);
        self.guide.run_with_stdin(command, None)
    }

    fn captures(&self) -> Vec<PathBuf> {
        fs::read_dir(&self.guide.records)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.is_dir())
            .collect()
    }

    fn write(&self, settings: &Value) {
        private_file(&self.source, settings.to_string());
    }
}

fn groups(settings: &Value, event: &str) -> Vec<Value> {
    settings["hooks"][event]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

fn handler(command: &str) -> Value {
    json!({"type": "command", "command": command})
}

#[test]
fn direct_and_nested_recipe_steps_run_extra_hooks_after_amplihack_hooks() {
    let fixture = Fixture::new();
    let parent = fixture.guide.root.join("extra-hooks-parent.yaml");
    private_file(&parent, PARENT);
    private_file(
        &fixture
            .guide
            .home
            .join(".amplihack/.claude/recipes/extra-hooks-child.yaml"),
        CHILD,
    );
    let project = fixture.guide.root.join("project");
    crate::support::git_fixture::init_with_commit(&project);
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let runner = crate::pinned_runner::pinned_runner(manifest.parent().unwrap().parent().unwrap());

    let run = |source: Option<&Path>| {
        let mut command = fixture.command(&["recipe", "run"]);
        command
            .arg(&parent)
            .args(["--no-detach", "-w"])
            .arg(&project)
            .current_dir(&fixture.guide.root)
            .env("RECIPE_RUNNER_RS_PATH", &runner)
            .env("AMPLIHACK_AGENT_BINARY", "claude")
            .env("AMPLIHACK_LAUNCHER_BINARY", amplihack_bin());
        if let Some(source) = source {
            command.env(SETTING, source);
        }
        let output = fixture.guide.run_with_stdin(command, None);
        assert!(output.status.success(), "{}", show(&output));
        let captures = fixture.captures();
        assert_eq!(captures.len(), 2, "{}", show(&output));
        (captures, output)
    };

    let (baseline, output) = run(None);
    let ignored_keys = ["ignoredRecipeEnvironment", "ignoredRecipePermissions"];
    let diagnostic = stderr(&output);
    assert!(ignored_keys.iter().all(|key| !diagnostic.contains(key)));
    let original = fs::read(baseline[0].join("settings.json")).unwrap();
    assert_eq!(
        fs::read(baseline[1].join("settings.json")).unwrap(),
        original
    );
    let own: Value = serde_json::from_slice(&original).unwrap();
    for capture in baseline {
        assert!(!capture.join("events").exists());
        fs::remove_dir_all(capture).unwrap();
    }

    let own_start = &own["hooks"]["SessionStart"][0]["hooks"][0];
    assert!(own_start["command"].is_string());
    assert!(!groups(&own, "PostToolUse").is_empty());
    let start = json!({"hooks": [handler(START)]});
    let post = json!({"matcher": "Bash", "hooks": [handler(POST)]});
    fixture.write(&json!({
        "hooks": {
            "SessionStart": [{"hooks": [own_start, handler(START), handler(START)]}],
            "PostToolUse": [post]
        },
        (ignored_keys[0]): {"UNUSED_FIXTURE_KEY": "ignored"},
        (ignored_keys[1]): {}
    }));
    let mut expected = own;
    expected["hooks"]["SessionStart"]
        .as_array_mut()
        .unwrap()
        .push(start);
    expected["hooks"]["PostToolUse"]
        .as_array_mut()
        .unwrap()
        .push(post);
    let mut prompts = Vec::new();
    // A valid file at the same relative name in the recipe cwd must not win.
    let relative = Path::new(fixture.source.file_name().unwrap());
    private_file(&project.join(relative), "{}");
    let (captures, output) = run(Some(relative));
    let diagnostic = stderr(&output);
    let notices: Vec<_> = diagnostic
        .lines()
        .filter(|line| ignored_keys.iter().any(|key| line.contains(key)))
        .collect();
    assert_eq!(notices.len(), 2, "{}", show(&output));
    for capture in captures {
        let step = fs::read_to_string(capture.join("step-id")).unwrap();
        let step = step.trim_end();
        assert!(!step.is_empty());
        let matching: Vec<_> = notices.iter().filter(|line| line.contains(step)).collect();
        assert_eq!(matching.len(), 1, "{}", show(&output));
        assert!(
            ignored_keys
                .iter()
                .all(|key| matching[0].matches(key).count() == 1),
            "{}",
            show(&output)
        );
        let actual: Value =
            serde_json::from_slice(&fs::read(capture.join("settings.json")).unwrap()).unwrap();
        assert_eq!(actual, expected);
        assert_eq!(
            fs::read_to_string(capture.join("events")).unwrap(),
            "start\npost\n"
        );
        prompts.push(fs::read_to_string(capture.join("prompt")).unwrap());
    }
    for prompt in ["direct-step-3457", "nested-step-3457"] {
        assert_eq!(
            prompts
                .iter()
                .filter(|input| input.contains(prompt))
                .count(),
            1
        );
    }
}

#[test]
fn claude_deduplicates_by_exact_matcher_and_command() {
    let fixture = Fixture::new();
    let first = json!({"type": "command", "command": "printf", "args": ["first"]});
    let duplicate = json!({"type": "command", "command": "printf", "args": ["second"]});
    let conditional = json!({
        "type": "command", "command": "echo", "if": "Bash(git *)"
    });
    fixture.write(&json!({"hooks": {"PostToolUse": [
        {"hooks": [first, duplicate]},
        {"matcher": "*", "hooks": [first]},
        {"matcher": "", "hooks": [first]},
        {"matcher": "Bash", "hooks": [first, duplicate, conditional]},
        {"matcher": "Edit", "hooks": [first]},
        {"matcher": "Bash", "hooks": [conditional]}
    ]}}));
    let output = fixture.launch(&fixture.source);
    assert!(output.status.success(), "{}", show(&output));
    let capture = fixture.captures().pop().unwrap();
    let settings: Value =
        serde_json::from_slice(&fs::read(capture.join("settings.json")).unwrap()).unwrap();
    let groups = groups(&settings, "PostToolUse");
    assert_eq!(
        groups[groups.len() - 5..],
        [
            json!({"hooks": [first]}),
            json!({"matcher": "*", "hooks": [first]}),
            json!({"matcher": "", "hooks": [first]}),
            json!({"matcher": "Bash", "hooks": [first, conditional]}),
            json!({"matcher": "Edit", "hooks": [first]})
        ]
    );
}

#[test]
fn invalid_files_stop_before_claude_starts() {
    let fixture = Fixture::new();
    let attempt = |source: &Path, categories: &[&str]| {
        let output = fixture.launch(source);
        assert!(!output.status.success(), "{}", show(&output));
        let diagnostic = stderr(&output);
        assert!(
            diagnostic.contains(source.to_str().unwrap()),
            "{}",
            show(&output)
        );
        assert!(
            categories
                .iter()
                .any(|word| diagnostic.to_ascii_lowercase().contains(word)),
            "{}",
            show(&output)
        );
        assert!(fixture.captures().is_empty());
    };

    attempt(&fixture.source, &["no such file", "not found"]);
    fixture.write(&json!({}));
    for (mode, categories) in [
        (0o000, &["readable", "permission"][..]),
        (0o622, &["writable"]),
    ] {
        fs::set_permissions(&fixture.source, fs::Permissions::from_mode(mode)).unwrap();
        attempt(&fixture.source, categories);
    }
    fs::remove_file(&fixture.source).unwrap();
    private_file(&fixture.source, b"{");
    attempt(&fixture.source, &["json"]);
    for source in [
        r#"{"hooks":{"PostToolUse":[{"hooks":[{"type":"command","command":"echo first"}]}],"PostToolUse":[]}}"#,
        r#"{"hooks":{},"h\u006foks":{}}"#,
        r#"{"hooks":{"PostToolUse":[{"hooks":[{"type":"command","command":"echo first","command":"echo second"}]}]}}"#,
    ] {
        private_file(&fixture.source, source);
        attempt(&fixture.source, &["duplicate json key"]);
    }
    fixture.write(&json!({"hooks": {"SessionStart": [{"hooks": [handler("")]}]}}));
    attempt(&fixture.source, &["schema"]);
    for hooks in [
        json!({"UnknownEvent": [{"hooks": [handler(START)]}]}),
        json!({"SessionStart": [{"matcher": 5, "hooks": [handler(START)]}]}),
        json!({"SessionStart": [{"hooks": [{"type": "command", "command": START, "async": "yes"}]}]}),
    ] {
        fixture.write(&json!({"hooks": hooks}));
        attempt(&fixture.source, &["schema"]);
    }
    let link = fixture.guide.root.join("linked-settings.json");
    std::os::unix::fs::symlink(&fixture.source, &link).unwrap();
    attempt(&link, &["symlink"]);
}

#[test]
fn conditional_hooks_require_a_supported_claude_event() {
    let fixture = Fixture::new();
    let conditional =
        json!({"type": "command", "command": "echo conditional", "if": "Bash(git *)"});
    let group = json!({"hooks": [conditional]});
    fixture.write(&json!({"hooks": {"SessionStart": [group]}}));

    let output = fixture.launch(&fixture.source);
    assert!(!output.status.success(), "{}", show(&output));
    let diagnostic = stderr(&output);
    assert!(diagnostic.contains(fixture.source.to_str().unwrap()));
    assert!(diagnostic.contains("SessionStart"), "{diagnostic}");
    assert!(fixture.captures().is_empty());

    fixture.write(&json!({"hooks": {"PostToolUse": [group]}}));
    let output = fixture.launch(&fixture.source);
    assert!(output.status.success(), "{}", show(&output));
    let captures = fixture.captures();
    assert_eq!(captures.len(), 1, "{}", show(&output));
    let delivered =
        serde_json::from_slice(&fs::read(captures[0].join("settings.json")).unwrap()).unwrap();
    assert!(groups(&delivered, "PostToolUse").contains(&group));
}

#[test]
fn docker_claude_rebuilds_a_stale_image_and_delivers_validated_hooks() {
    let fixture = Fixture::new();
    let docker_record = fixture.guide.root.join("docker-run");
    let build_record = fixture.guide.root.join("docker-build");
    write_executable(
        &fixture.guide.tools.join("docker"),
        r#"#!/bin/sh
set -eu
case "$1" in
  info) exit 0 ;;
  images) printf '%s\n' fixture-image; exit 0 ;;
  image)
    if [ -f "$DOCKER_BUILD_RECORD" ] && [ ! -e "$REFUSE_LABEL" ]; then
      grep -Fxq 'org.amplihack.extra-launch-hooks=1' "$DOCKER_BUILD_RECORD"
      grep -Fxq "org.amplihack.version=$HOST_VERSION" "$DOCKER_BUILD_RECORD"
      printf '1|%s\n' "$HOST_VERSION"
    else
      # Even the current version label is insufficient without the capability.
      printf '|%s\n' "$HOST_VERSION"
    fi
    exit 0 ;;
  build) printf '%s\n' "$@" >> "$DOCKER_BUILD_RECORD"; exit 0 ;;
  run) shift ;;
  *) exit 1 ;;
esac
printf '%s\n' "$@" > "$DOCKER_RECORD"
mount=
settings=
while [ "$#" -gt 0 ]; do
  case "$1" in
    --mount)
      shift
      mount=$1 ;;
    AMPLIHACK_EXTRA_HOOKS_FILE=*)
      [ -z "$settings" ]
      settings=${1#*=}
      ;;
    amplihack:latest) shift; break ;;
  esac
  shift
done
case "$mount" in
  type=bind,\"source=*\",target="$settings",readonly) ;;
  *) exit 1 ;;
esac
source=${mount#type=bind,\"source=}
source=${source%%\"*}
[ "$source" != "$ORIGINAL_SETTINGS" ]
unset AMPLIHACK_EXTRA_HOOKS_FILE AMPLIHACK_RECIPE_LOG
if [ -f "$DOCKER_BUILD_RECORD" ]; then
  export AMPLIHACK_EXTRA_HOOKS_FILE="$source"
fi
export AMPLIHACK_IN_DOCKER=1
exec "$HOST_AMPLIHACK" "$@"
"#,
        0o700,
    );
    let refuse_label = fixture.guide.root.join("refuse-label");
    let log = fixture.guide.root.join("host-recipe.log");
    let launch = |source: &Path| {
        let mut command = fixture.command(&["claude", "--docker", "--", "-p", "direct"]);
        command
            .env(SETTING, source)
            .env("DOCKER_RECORD", &docker_record)
            .env("DOCKER_BUILD_RECORD", &build_record)
            .env("REFUSE_LABEL", &refuse_label)
            .env("HOST_AMPLIHACK", amplihack_bin())
            .env("HOST_VERSION", amplihack_cli::VERSION)
            .env("AMPLIHACK_RECIPE_LOG", &log)
            .env("ORIGINAL_SETTINGS", &fixture.source);
        fixture.guide.run_with_stdin(command, None)
    };

    fixture.write(&json!({"hooks": {"PostToolUse": [{"hooks": [handler(POST)]}]}}));
    fs::set_permissions(&fixture.source, fs::Permissions::from_mode(0o622)).unwrap();
    let refused = launch(&fixture.source);
    assert!(!refused.status.success(), "{}", show(&refused));
    assert!(stderr(&refused).contains("writable"), "{}", show(&refused));
    assert!(!docker_record.exists());
    assert!(!build_record.exists());

    fs::set_permissions(&fixture.source, fs::Permissions::from_mode(0o600)).unwrap();
    private_file(&refuse_label, b"");
    let incompatible = launch(&fixture.source);
    assert!(!incompatible.status.success(), "{}", show(&incompatible));
    assert!(build_record.is_file());
    assert!(!docker_record.exists());
    fs::remove_file(&refuse_label).unwrap();
    fs::remove_file(&build_record).unwrap();

    for source in [
        fixture.source.as_path(),
        Path::new(fixture.source.file_name().unwrap()),
    ] {
        let output = launch(source);
        assert!(output.status.success(), "{}", show(&output));
        let captures = fixture.captures();
        assert_eq!(captures.len(), 1, "{}", show(&output));
        assert_eq!(
            fs::read_to_string(captures[0].join("events")).unwrap(),
            "post\n"
        );
        fs::remove_dir_all(&captures[0]).unwrap();
        let args = fs::read_to_string(&docker_record).unwrap();
        assert!(args.contains("AMPLIHACK_EXTRA_HOOKS_FILE=/run/"), "{args}");
        assert!(
            !args.contains(&format!("{SETTING}={}", source.display())),
            "{args}"
        );
        assert!(!args.contains("AMPLIHACK_RECIPE_LOG"), "{args}");
    }
    let builds = fs::read_to_string(build_record).unwrap();
    assert_eq!(builds.lines().filter(|line| *line == "build").count(), 1);
}

#[test]
fn docker_steps_record_omissions_with_a_stale_image() {
    let fixture = Fixture::new();
    fixture.write(&json!({"hooks": {
        "SessionStart": [{"hooks": [handler(START)]}],
        "PostToolUse": [{"hooks": [handler(POST)]}],
        "Notification": [{"hooks": []}]
    }}));
    write_executable(
        &fixture.guide.tools.join("docker"),
        r#"#!/bin/sh
set -eu
case "$1" in
  info) exit 0 ;;
  images) printf '%s\n' stale-image ;;
  run)
    printf '%s\n' "$@" > "$DOCKER_RECORD"
    exit "$DOCKER_EXIT_CODE"
    ;;
  *) exit 1 ;;
esac
"#,
        0o700,
    );
    let docker_record = fixture.guide.root.join("docker-run");
    for (agent, cli_args, exit_code) in [
        ("codex", ["exec", "-"], 0),
        ("copilot", ["-p", "direct"], 0),
        ("codex", ["exec", "-"], 42),
    ] {
        let log = fixture
            .guide
            .root
            .join(format!("{agent}-{exit_code}-recipe.log"));
        let mut command = fixture.command(&[agent, "--docker", "--"]);
        command
            .args(cli_args)
            .env(SETTING, &fixture.source)
            .env("DOCKER_RECORD", &docker_record)
            .env("DOCKER_EXIT_CODE", exit_code.to_string())
            .env("AMPLIHACK_RECIPE_RUN_ID", "docker-step-3457")
            .env("AMPLIHACK_RECIPE_LOG", &log);
        let output = fixture.guide.run_with_stdin(command, None);
        assert_eq!(output.status.code(), Some(exit_code), "{}", show(&output));
        let notice =
            fs::read_to_string(log).unwrap_or_else(|error| panic!("{error}: {}", show(&output)));
        assert_eq!(notice.lines().count(), 1, "{notice}");
        for identifier in [agent, "docker-step-3457", "SessionStart", "PostToolUse"] {
            assert!(notice.contains(identifier), "{notice}");
        }
        assert!(!notice.contains("Notification"), "{notice}");
        let args = fs::read_to_string(&docker_record).unwrap();
        assert!(!args.contains("AMPLIHACK_RECIPE_LOG"), "{args}");
        assert!(!args.contains(SETTING), "{args}");
    }
}

#[test]
fn detached_recipe_reports_a_non_utf8_hooks_path_before_starting_a_pane() {
    let fixture = Fixture::new();
    let pane = fixture.guide.root.join("pane-started");
    write_executable(
        &fixture.guide.tools.join("tmux"),
        r#"#!/bin/sh
case "$1" in
  -V) exit 0 ;;
  new-session) touch "$PANE_STARTED" ;;
esac
exit 1
"#,
        0o700,
    );
    let project = fixture.guide.root.join("project");
    crate::support::git_fixture::init_with_commit(&project);
    let source = fixture
        .guide
        .root
        .join(OsStr::from_bytes(b"hooks-\xff.json"));
    private_file(&source, b"{}");
    for path in [&source, &source.with_extension("missing")] {
        let mut command = fixture.command(&["recipe", "run"]);
        command
            .arg(&fixture.guide.recipe)
            .args(["--detach", "-w"])
            .arg(&project)
            .env(SETTING, path)
            .env("PANE_STARTED", &pane);
        let output = fixture.guide.run_with_stdin(command, None);
        assert!(!output.status.success(), "{}", show(&output));
        let diagnostic = stderr(&output);
        assert!(diagnostic.contains(&format!("{path:?}")), "{diagnostic}");
        assert!(diagnostic.contains("UTF-8"), "{diagnostic}");
        assert!(!pane.exists(), "{}", show(&output));
    }
}

#[test]
fn other_settings_keys_are_reported_together_once() {
    let fixture = Fixture::new();
    fixture.write(&json!({
        "hooks": {},
        "ignoredAlpha": "fixture",
        "ignoredBeta": {"fixture": "value"}
    }));
    let output = fixture.launch(&fixture.source);
    assert!(output.status.success(), "{}", show(&output));
    let diagnostic = stderr(&output);
    assert_eq!(diagnostic.matches("ignoredAlpha").count(), 1);
    assert_eq!(diagnostic.matches("ignoredBeta").count(), 1);
    assert!(
        diagnostic
            .lines()
            .any(|line| line.contains("ignoredAlpha") && line.contains("ignoredBeta"))
    );
    let captures = fixture.captures();
    assert_eq!(captures.len(), 1);
    let settings: Value =
        serde_json::from_slice(&fs::read(captures[0].join("settings.json")).unwrap()).unwrap();
    assert_eq!(settings.as_object().unwrap().len(), 1);
    assert!(settings["hooks"].is_object());
}

#[test]
fn extra_hooks_keep_explicit_claude_settings() {
    let fixture = Fixture::new();
    fixture.write(&json!({"hooks": {
        "SessionStart": [{"matcher": "*", "hooks": [handler(START)]}],
        "PostToolUse": [{"hooks": [handler(POST)]}]
    }}));
    let caller = json!({
        "env": {"CALLER_SETTING": "kept"},
        "hooks": {"SessionStart": [{"matcher": "*", "hooks": [handler(START)]}]}
    });
    private_file(&fixture.guide.root.join("caller.json"), caller.to_string());
    let inline = format!("--settings={caller}");
    for options in [&["--settings", "caller.json"][..], &[inline.as_str()][..]] {
        let mut command = fixture.command(&["claude", "-p", "direct"]);
        command
            .args(options)
            .current_dir(&fixture.guide.root)
            .env(SETTING, &fixture.source);
        let output = fixture.guide.run_with_stdin(command, None);
        assert!(output.status.success(), "{}", show(&output));
        let captures = fixture.captures();
        assert_eq!(captures.len(), 1);
        let capture = &captures[0];
        let contents: Value =
            serde_json::from_slice(&fs::read(capture.join("settings.json")).unwrap()).unwrap();
        assert_eq!(contents["env"], caller["env"]);
        for (event, command) in [("SessionStart", START), ("PostToolUse", POST)] {
            let groups = groups(&contents, event);
            assert!(
                groups[0]["hooks"][0]["command"]
                    .as_str()
                    .unwrap()
                    .contains("amplihack-hooks")
            );
            assert_eq!(groups.len(), 2);
            assert_eq!(groups[1]["hooks"][0]["command"], command);
        }
        assert_eq!(
            fs::read_to_string(capture.join("events")).unwrap(),
            "start\npost\n"
        );
        fs::remove_dir_all(capture).unwrap();
    }
}

#[test]
fn unset_extra_hooks_preserve_exit_status_and_session_after_pre_spawn_signal() {
    let fixture = Fixture::new();
    let fifo = fixture.guide.root.join("launch-stamp");
    fifo_release::mkfifo(&fifo);
    let stamp = fixture.guide.home.join(".amplihack/.installed-version");
    // The version probe replaces the already-read startup stamp. Claude's
    // hook settings preparation reads it again after signal registration.
    write_executable(
        &fixture.guide.tools.join("claude"),
        r#"#!/bin/sh
set -eu
if [ "$1" = "--version" ]; then
    ln -sf "$LAUNCH_STAMP_FIFO" "$LAUNCH_STAMP"
    printf '%s\n' '2.1.319 (Claude Code)'
    exit 0
fi
printf '%s\n' done
"#,
        0o700,
    );
    let mut command = fixture.command(&["claude", "--subprocess-safe", "--", "-p", "signal"]);
    command
        .env_remove(SETTING)
        .env("LAUNCH_STAMP", stamp)
        .env("LAUNCH_STAMP_FIFO", &fifo)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut launch = fifo_release::start(command, &fifo, "Claude launch");
    let sessions = amplihack_types::ProjectDirs::from_root(&fixture.guide.root).sessions_log_file();
    let active: Value =
        serde_json::from_str(fs::read_to_string(&sessions).unwrap().trim()).unwrap();
    assert_eq!(active["status"], "active");
    // SAFETY: the launcher PID belongs to the child blocked on this test's FIFO.
    assert_eq!(
        unsafe { libc::kill(launch.pid() as libc::pid_t, libc::SIGINT) },
        0
    );
    let output = launch.finish();
    assert_eq!(output.status.code(), Some(0), "{}", show(&output));
    let log = fs::read_to_string(sessions).unwrap();
    let entries: Vec<Value> = log
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[1]["session_id"], active["session_id"]);
    assert_eq!(entries[1]["status"], "completed");
}

#[test]
fn codex_guidance_still_depends_on_amplihack_hooks() {
    let fixture = Fixture::new();
    write_executable(&fixture.guide.tools.join("codex"), CODEX, 0o700);
    let hooks = json!({"hooks": {
        "PostToolUse": [{"hooks": [handler("bin/hook post-tool-use")]}],
        "UserPromptSubmit": [{"hooks": [handler("bin/hook user-prompt")]}]
    }});
    fixture.write(&hooks);
    for (run_id, event) in [
        ("codex-extra-only", "guidance_step_unhooked"),
        ("codex-with-own-hooks", "guidance_step_hooked"),
    ] {
        let run = fixture.guide.make_run(run_id, run_id);
        let guidance = run.join("guidance");
        let mut command = fixture.command(&["codex", "--subprocess-safe", "--", "exec", "-"]);
        command
            .env("AMPLIHACK_RECIPE_RUN_ID", run_id)
            .env("AMPLIHACK_RUN_GUIDANCE_DIRS", &guidance)
            .env("AMPLIHACK_RECIPE_LOG", run.join("recipe.log"))
            .env(SETTING, &fixture.source);
        let output = fixture
            .guide
            .run_with_stdin(command, Some(b"test prompt\n"));
        assert!(output.status.success(), "{}", show(&output));
        let captures = fixture.captures();
        assert_eq!(captures.len(), 1, "{}", show(&output));
        let step = fs::read_to_string(captures[0].join("step-id")).unwrap();
        assert!(
            fixture
                .guide
                .log(&guidance)
                .iter()
                .any(|record| record["event"] == event && record["step_id"] == step.trim_end()),
            "{}",
            show(&output),
        );
        fs::remove_dir_all(&captures[0]).unwrap();
        private_file(
            &fixture.guide.codex_home.join("hooks.json"),
            hooks.to_string(),
        );
    }
}

#[test]
fn foreground_recipe_records_codex_and_copilot_omissions() {
    for (agent, refuse_append) in [("codex", false), ("copilot", false), ("codex", true)] {
        let fixture = Fixture::new();
        write_executable(&fixture.guide.tools.join("codex"), CODEX, 0o700);
        write_executable(
            &fixture.guide.tools.join("copilot"),
            r#"#!/bin/sh
set -eu
if [ "$1" = --version ]; then
  printf '%s\n' '0.0.440'
  exit 0
fi
rec="$AMPLIHACK_3457_RECORD_DIR/$$"
mkdir "$rec"
printf '%s\n' "$AMPLIHACK_GUIDANCE_STEP_ID" > "$rec/step-id"
printf '%s\0' "$@" > "$rec/argv"
printf '%s\n' done
"#,
            0o700,
        );
        fixture.write(&json!({"hooks": {
            "SessionStart": [{"hooks": [handler("touch omitted-start-hook")]}],
            "Notification": [{"hooks": [handler("touch omitted-notification-hook")]}]
        }}));
        let recipe = fixture.guide.root.join("extra-hooks-child.yaml");
        private_file(&recipe, CHILD);
        let project = fixture.guide.root.join("project");
        crate::support::git_fixture::init_with_commit(&project);
        let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
        let runner =
            crate::pinned_runner::pinned_runner(manifest.parent().unwrap().parent().unwrap());
        let mut command = fixture.command(&["recipe", "run"]);
        command
            .arg(&recipe)
            .args(["--no-detach", "-w"])
            .arg(&project)
            .env("RECIPE_RUNNER_RS_PATH", &runner)
            .env("AMPLIHACK_AGENT_BINARY", agent)
            .env("AMPLIHACK_LAUNCHER_BINARY", amplihack_bin())
            .env("AMPLIHACK_WORK_ROOT", &fixture.guide.work)
            .env_remove("AMPLIHACK_RECIPE_LOG")
            .env(SETTING, &fixture.source);
        let log = fixture.guide.root.join("refused-recipe.log");
        let target = fixture.guide.root.join("refused-target.log");
        if refuse_append {
            private_file(&target, b"original log\n");
            std::os::unix::fs::symlink(&target, &log).unwrap();
            command.env("AMPLIHACK_RECIPE_LOG", &log);
        }
        let output = fixture.guide.run_with_stdin(command, None);
        assert!(output.status.success(), "{}", show(&output));
        let captures = fixture.captures();
        assert_eq!(captures.len(), 1, "{}", show(&output));
        let step = fs::read_to_string(captures[0].join("step-id")).unwrap();
        let step = step.trim_end();
        assert!(!step.is_empty());
        let args = fs::read_to_string(captures[0].join("argv")).unwrap();
        assert!(!args.contains("omitted-start-hook"), "{args:?}");
        assert!(!args.contains("omitted-notification-hook"), "{args:?}");
        if refuse_append {
            let output = stderr(&output);
            let notices: Vec<_> = output
                .lines()
                .filter(|line| line.contains(step) && line.contains("Notification"))
                .collect();
            assert_eq!(notices.len(), 1, "{output}");
            assert!(notices[0].contains("SessionStart"), "{output}");
            assert_eq!(fs::read_to_string(&target).unwrap(), "original log\n");
            continue;
        }
        let notices: Vec<_> = fs::read_dir(fixture.guide.work.join("runs"))
            .unwrap()
            .filter_map(|entry| fs::read_to_string(entry.unwrap().path().join("recipe.log")).ok())
            .collect();
        assert_eq!(notices.len(), 1, "{}", show(&output));
        let notice = &notices[0];
        assert_eq!(notice.lines().count(), 1, "{notice}");
        assert!(notice.contains(step), "{notice}");
        assert!(notice.contains("Notification"), "{notice}");
        assert!(notice.contains("SessionStart"), "{notice}");
    }
}
