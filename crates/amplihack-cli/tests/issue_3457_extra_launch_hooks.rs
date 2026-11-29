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
printf '%s\0' "$@" > "$rec/argv"
prev=
for arg do
  if [ "$prev" = "--settings" ]; then cp "$arg" "$rec/settings.json"; fi
  prev=$arg
done
export HOOK_RECORD="$rec/events"
jq -r '.hooks | (.SessionStart[], .PostToolUse[]) | .hooks[] |
  if .command == "fixture-hook" then ([.command] + (.args // [])) | @sh
  else .command | select(startswith("printf ")) end' "$rec/settings.json" > "$rec/commands"
while IFS= read -r hook; do
  sh -c "$hook"
done < "$rec/commands"
printf '%s\n' done
"#;

const COPILOT: &str = r#"#!/bin/sh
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
exit "${AGENT_EXIT_CODE:-0}"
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
fn claude_deduplicates_by_exact_matcher_and_invocation() {
    let fixture = Fixture::new();
    let first = json!({"type": "command", "command": "printf", "args": ["first"]});
    let second = json!({"type": "command", "command": "printf", "args": ["second"]});
    let conditional = json!({
        "type": "command", "command": "echo", "if": "Bash(git *)"
    });
    fixture.write(&json!({"hooks": {"PostToolUse": [
        {"hooks": [first, second, first]},
        {"matcher": "*", "hooks": [first]},
        {"matcher": "", "hooks": [first]},
        {"matcher": "Bash", "hooks": [first, second, second, conditional]},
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
            json!({"hooks": [first, second]}),
            json!({"matcher": "*", "hooks": [first]}),
            json!({"matcher": "", "hooks": [first]}),
            json!({"matcher": "Bash", "hooks": [first, second, conditional]}),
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

// Keep the launch boundary real: the Docker double resolves bind mounts and
// starts the inner launcher. The agent, including its step ID, is captured
// only if that launcher reaches spawn.
const DOCKER: &str = r#"#!/bin/sh
set -eu
case "$1" in
  info) exit 0 ;;
  images) printf '%s\n' fixture-image; exit 0 ;;
  image)
    if [ "$4" = "{{.Os}}/{{.Architecture}}" ]; then
      printf '%s\n' "$DOCKER_IMAGE_PLATFORM"
    elif [ -f "$DOCKER_BUILD_RECORD" ] && [ ! -e "$REFUSE_LABEL" ]; then
      printf '2|%s\n' "$HOST_VERSION"
    else
      printf '1|%s\n' "$HOST_VERSION"
    fi
    exit 0 ;;
  build)
    printf '%s\n' "$@" >> "$DOCKER_BUILD_RECORD"
    grep -Fxq -- "--platform=$DOCKER_IMAGE_PLATFORM" "$DOCKER_BUILD_RECORD"
    grep -Fxq 'org.amplihack.extra-launch-hooks=2' "$DOCKER_BUILD_RECORD"
    grep -Fxq "org.amplihack.version=$HOST_VERSION" "$DOCKER_BUILD_RECORD"
    while [ "$1" != "-f" ]; do shift; done
    definition=$2
    launcher="${definition%/*}/amplihack"
    grep -Fxq 'COPY amplihack /usr/local/bin/amplihack' "$definition"
    grep -Fxq 'RUN ["/usr/local/bin/amplihack", "--version"]' "$definition"
    cmp "$launcher" "$HOST_AMPLIHACK"
    "$launcher" --version
    exit 0 ;;
  run) shift ;;
  *) exit 1 ;;
esac
printf '%s\n' "$@" > "$DOCKER_RECORD"
unset AMPLIHACK_EXTRA_HOOKS_FILE AMPLIHACK_RECIPE_LOG AMPLIHACK_RECIPE_LOG_RELAY
while [ "$#" -gt 0 ]; do
  case "$1" in
    --mount)
      shift
      mount=$1
      source=${mount#type=bind,\"source=}
      source=${source%%\"*}
      case "$mount" in
        type=bind,\"source=*\",target=/run/amplihack-extra-hooks.json,readonly)
          [ "$source" != "$ORIGINAL_SETTINGS" ]
          export AMPLIHACK_EXTRA_HOOKS_FILE="$source" ;;
        type=bind,\"source=*\",target=/run/amplihack-launch-notices)
          export AMPLIHACK_RECIPE_LOG_RELAY="$source" ;;
        *) exit 1 ;;
      esac ;;
    amplihack:latest) shift; break ;;
  esac
  shift
done
[ -n "$AMPLIHACK_EXTRA_HOOKS_FILE" ]
[ -n "$AMPLIHACK_RECIPE_LOG_RELAY" ]
if [ "${DOCKER_REFUSE_INNER_SETTINGS:-0}" = 1 ]; then
  export AMPLIHACK_EXTRA_HOOKS_FILE="$AMPLIHACK_EXTRA_HOOKS_FILE.missing"
fi
export AMPLIHACK_IN_DOCKER=1
exec "$HOST_AMPLIHACK" "$@"
"#;

struct DockerFixture {
    fixture: Fixture,
    run_record: PathBuf,
    build_record: PathBuf,
    refuse_label: PathBuf,
}

impl DockerFixture {
    fn new() -> Self {
        let fixture = Fixture::new();
        write_executable(&fixture.guide.tools.join("docker"), DOCKER, 0o700);
        Self {
            run_record: fixture.guide.root.join("docker-run"),
            build_record: fixture.guide.root.join("docker-build"),
            refuse_label: fixture.guide.root.join("refuse-label"),
            fixture,
        }
    }

    fn command(&self, agent: &str, log: &Path) -> Command {
        let architecture = match std::env::consts::ARCH {
            "x86_64" => "amd64",
            "aarch64" => "arm64",
            arch => arch,
        };
        let mut command = self.fixture.command(&[agent, "--docker", "--"]);
        command
            .env(SETTING, &self.fixture.source)
            .env("DOCKER_RECORD", &self.run_record)
            .env("DOCKER_BUILD_RECORD", &self.build_record)
            .env("DOCKER_IMAGE_PLATFORM", format!("linux/{architecture}"))
            .env("REFUSE_LABEL", &self.refuse_label)
            .env("HOST_AMPLIHACK", amplihack_bin())
            .env("HOST_VERSION", amplihack_cli::VERSION)
            .env("AMPLIHACK_RECIPE_LOG", log)
            .env("ORIGINAL_SETTINGS", &self.fixture.source);
        command
    }
}

#[test]
fn docker_claude_validates_hooks_and_uses_a_compatible_image() {
    let docker = DockerFixture::new();
    let fixture = &docker.fixture;
    let log = fixture.guide.root.join("host-recipe.log");
    let launch = |source: &Path, platform: Option<&str>| {
        let mut command = docker.command("claude", &log);
        command.args(["-p", "direct"]).env(SETTING, source);
        if let Some(platform) = platform {
            command.env("DOCKER_IMAGE_PLATFORM", platform);
        }
        fixture.guide.run_with_stdin(command, None)
    };

    fixture.write(&json!({"hooks": {"PostToolUse": [{"hooks": [handler(POST)]}]}}));
    fs::set_permissions(&fixture.source, fs::Permissions::from_mode(0o622)).unwrap();
    let refused = launch(&fixture.source, None);
    assert!(!refused.status.success(), "{}", show(&refused));
    assert!(stderr(&refused).contains("writable"), "{}", show(&refused));
    assert!(!docker.run_record.exists());
    assert!(!docker.build_record.exists());

    fs::set_permissions(&fixture.source, fs::Permissions::from_mode(0o600)).unwrap();
    let incompatible_platform = launch(&fixture.source, Some("linux/s390x"));
    assert!(
        !incompatible_platform.status.success(),
        "{}",
        show(&incompatible_platform)
    );
    assert!(!docker.build_record.exists());
    assert!(!docker.run_record.exists());

    if cfg!(target_os = "linux") {
        private_file(&docker.refuse_label, b"");
        let incompatible = launch(&fixture.source, None);
        assert!(!incompatible.status.success(), "{}", show(&incompatible));
        assert!(docker.build_record.is_file());
        assert!(!docker.run_record.exists());
        fs::remove_file(&docker.refuse_label).unwrap();
        fs::remove_file(&docker.build_record).unwrap();
    } else {
        // An installed non-Linux launcher can still use a compatible image.
        private_file(&docker.build_record, b"");
    }

    for source in [
        fixture.source.as_path(),
        Path::new(fixture.source.file_name().unwrap()),
    ] {
        let output = launch(source, None);
        assert!(output.status.success(), "{}", show(&output));
        let captures = fixture.captures();
        assert_eq!(captures.len(), 1, "{}", show(&output));
        assert_eq!(
            fs::read_to_string(captures[0].join("events")).unwrap(),
            "post\n"
        );
        fs::remove_dir_all(&captures[0]).unwrap();
        let args = fs::read_to_string(&docker.run_record).unwrap();
        assert!(args.contains("AMPLIHACK_EXTRA_HOOKS_FILE=/run/"), "{args}");
        assert!(
            !args.contains(&format!("{SETTING}={}", source.display())),
            "{args}"
        );
        assert!(!args.contains("AMPLIHACK_RECIPE_LOG="), "{args}");
    }
    let builds = fs::read_to_string(&docker.build_record).unwrap();
    let expected = usize::from(cfg!(target_os = "linux"));
    assert_eq!(
        builds.lines().filter(|line| *line == "build").count(),
        expected
    );
}

#[test]
fn docker_only_reports_started_agents_and_uses_their_step_id() {
    let docker = DockerFixture::new();
    let fixture = &docker.fixture;
    // Model a compatible, prebuilt Linux image on all host platforms.
    private_file(&docker.build_record, b"");
    write_executable(&fixture.guide.tools.join("codex"), CODEX, 0o700);
    write_executable(&fixture.guide.tools.join("copilot"), COPILOT, 0o700);
    fixture.write(&json!({"hooks": {
        "SessionStart": [{"hooks": [handler(START)]}],
        "PostToolUse": [{"hooks": [handler(POST)]}],
        "Notification": [{"hooks": []}]
    }}));
    let guidance = fixture.guide.root.join("run/guidance");
    crate::support::recipe_guide::private_dir(&guidance);
    for (agent, cli_args, pre_spawn_failure, agent_exit, expected_exit) in [
        ("codex", ["exec", "-"], true, 0, 1),
        ("codex", ["exec", "-"], false, 0, 0),
        ("copilot", ["-p", "direct"], false, 0, 0),
        ("codex", ["exec", "-"], false, 42, 42),
    ] {
        let log = fixture
            .guide
            .root
            .join(format!("{agent}-{expected_exit}-recipe.log"));
        let mut command = docker.command(agent, &log);
        command
            .args(cli_args)
            .env(
                "DOCKER_REFUSE_INNER_SETTINGS",
                if pre_spawn_failure { "1" } else { "0" },
            )
            .env("AGENT_EXIT_CODE", agent_exit.to_string())
            .env("AMPLIHACK_RECIPE_RUN_ID", "docker-step-3457")
            .env("AMPLIHACK_RUN_GUIDANCE_DIRS", &guidance);
        let output = fixture.guide.run_with_stdin(command, None);
        assert_eq!(
            output.status.code(),
            Some(expected_exit),
            "{}",
            show(&output)
        );
        let captures = fixture.captures();
        if pre_spawn_failure {
            assert!(captures.is_empty());
            assert!(!log.exists());
            continue;
        }
        assert_eq!(captures.len(), 1, "{}", show(&output));
        let step = fs::read_to_string(captures[0].join("step-id")).unwrap();
        assert!(step.starts_with("docker-step-3457-"), "{step:?}");
        let notice =
            fs::read_to_string(log).unwrap_or_else(|error| panic!("{error}: {}", show(&output)));
        assert_eq!(notice.lines().count(), 1, "{notice}");
        for identifier in [agent, step.trim_end(), "SessionStart", "PostToolUse"] {
            assert!(notice.contains(identifier), "{notice}");
        }
        assert!(!notice.contains("Notification"), "{notice}");
        assert!(!captures[0].join("events").exists());
        fs::remove_dir_all(&captures[0]).unwrap();
        let args = fs::read_to_string(&docker.run_record).unwrap();
        assert!(!args.contains("AMPLIHACK_RECIPE_LOG="), "{args}");
        assert!(!args.contains(fixture.source.to_str().unwrap()), "{args}");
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
fn repeated_claude_settings_keep_all_sources_and_apply_later_overrides() {
    let fixture = Fixture::new();
    fixture.write(&json!({"hooks": {"PostToolUse": [{"hooks": [handler(POST)]}]}}));
    private_file(
        &fixture.guide.root.join("caller.json"),
        json!({
            "env": {"FILE_ONLY": "kept", "ORDER": "file"},
            "permissions": {"allow": ["Read"]},
            "hooks": {"SessionStart": [{"hooks": [handler(START)]}]}
        })
        .to_string(),
    );
    let inline = json!({
        "env": {"INLINE_ONLY": "kept", "ORDER": "inline"},
        "permissions": {"allow": ["Glob"]},
        "hooks": {"SessionStart": [{"hooks": [handler("printf '%s\\n' inline >> \"$HOOK_RECORD\"")]}]}
    });
    let inline_arg = format!("--settings={inline}");
    let mut command = fixture.command(&["claude", "-p", "direct"]);
    command
        .args(["--settings", "caller.json", &inline_arg])
        .current_dir(&fixture.guide.root)
        .env(SETTING, &fixture.source);
    let output = fixture.guide.run_with_stdin(command, None);
    assert!(output.status.success(), "{}", show(&output));
    let captures = fixture.captures();
    assert_eq!(captures.len(), 1);
    let capture = &captures[0];
    let settings: Value =
        serde_json::from_slice(&fs::read(capture.join("settings.json")).unwrap()).unwrap();
    assert_eq!(
        settings["env"],
        json!({"FILE_ONLY": "kept", "INLINE_ONLY": "kept", "ORDER": "inline"})
    );
    assert_eq!(settings["permissions"]["allow"], json!(["Read", "Glob"]));
    assert_eq!(
        fs::read_to_string(capture.join("events")).unwrap(),
        "start\ninline\npost\n"
    );
}

#[test]
fn command_deduplication_preserves_exec_arguments_and_shell_form() {
    let fixture = Fixture::new();
    write_executable(
        &fixture.guide.tools.join("fixture-hook"),
        r#"#!/bin/sh
printf '%s\n' "${1:-without-args}" >> "$HOOK_RECORD"
"#,
        0o700,
    );
    let first = json!({"type": "command", "command": "fixture-hook", "args": ["first value"]});
    let second = json!({"type": "command", "command": "fixture-hook", "args": ["second value"]});
    let no_args = json!({"type": "command", "command": "fixture-hook", "args": []});
    let shell = handler("fixture-hook");
    let caller = json!({"hooks": {"PostToolUse": [{"matcher": "Bash", "hooks": [first]}]}});
    fixture.write(&json!({"hooks": {"PostToolUse": [{
        "matcher": "Bash", "hooks": [first, second, no_args, shell, second]
    }]}}));
    let mut command = fixture.command(&["claude", "-p", "direct"]);
    command
        .args(["--settings", &caller.to_string()])
        .env(SETTING, &fixture.source);
    let output = fixture.guide.run_with_stdin(command, None);
    assert!(output.status.success(), "{}", show(&output));
    let captures = fixture.captures();
    assert_eq!(captures.len(), 1);
    let capture = &captures[0];
    let settings: Value =
        serde_json::from_slice(&fs::read(capture.join("settings.json")).unwrap()).unwrap();
    let handlers: Vec<_> = groups(&settings, "PostToolUse")
        .into_iter()
        .filter(|group| group["matcher"] == "Bash")
        .flat_map(|group| group["hooks"].as_array().unwrap().clone())
        .collect();
    assert_eq!(handlers, [first, second, no_args, shell]);
    assert_eq!(
        fs::read_to_string(capture.join("events")).unwrap(),
        "first value\nsecond value\nwithout-args\nwithout-args\n"
    );
}

#[test]
fn claude_safe_mode_with_extra_hooks_reports_a_conflict_before_spawn() {
    let fixture = Fixture::new();
    fixture.write(&json!({"hooks": {"PostToolUse": [{"hooks": [handler(POST)]}]}}));
    let mut command = fixture.command(&["claude", "-p", "direct", "--safe-mode"]);
    command.env(SETTING, &fixture.source);
    let output = fixture.guide.run_with_stdin(command, None);
    assert!(!output.status.success(), "{}", show(&output));
    let diagnostic = stderr(&output);
    assert!(diagnostic.contains("--safe-mode"), "{diagnostic}");
    assert!(
        diagnostic.contains(fixture.source.to_str().unwrap()),
        "{diagnostic}"
    );
    assert!(fixture.captures().is_empty());

    let command = fixture.command(&["claude", "-p", "direct", "--safe-mode"]);
    let output = fixture.guide.run_with_stdin(command, None);
    assert!(output.status.success(), "{}", show(&output));
    let captures = fixture.captures();
    assert_eq!(captures.len(), 1);
    let argv = fs::read_to_string(captures[0].join("argv")).unwrap();
    assert!(argv.split('\0').any(|arg| arg == "--safe-mode"));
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
        write_executable(&fixture.guide.tools.join("copilot"), COPILOT, 0o700);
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
