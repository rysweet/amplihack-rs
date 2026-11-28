//! Exercise extra launch hooks through the pinned runner and real launcher.

#![cfg(unix)]

use crate::support::amplihack_bin::amplihack_bin;
use crate::support::exec_stub::write_executable;
use crate::support::fifo_release;
use crate::support::recipe_guide::{GuideFixture, private_file, show, stderr};
use serde_json::{Value, json};
use std::fs;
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
version=${FIXTURE_CODEX_VERSION:-0.166.0}
case "$1" in
  --version) printf 'codex-cli %s\n' "$version"; exit 0 ;;
  plugin) printf '%s\n' '{"installed":[]}'; exit 0 ;;
  app-server)
    if [ "${AMPLIHACK_3457_RENDEZVOUS:-}" ]; then
      IFS= read -r initialize
      printf '%s' '{"id":1'
      touch "$AMPLIHACK_3457_RENDEZVOUS/probe-started"
      IFS= read -r message < "$AMPLIHACK_3457_RENDEZVOUS/release"
    fi
    exit 1 ;;
esac
if [ "$version" = "0.98.0" ]; then
  for arg do
    if [ "$arg" = "--dangerously-bypass-hook-trust" ]; then exit 2; fi
  done
fi
rec="$AMPLIHACK_3457_RECORD_DIR/$$"
mkdir "$rec"
cat > "$rec/prompt"
printf '%s\n' "${AMPLIHACK_GUIDANCE_STEP_ID:-}" > "$rec/step-id"
printf '%s\0' "$@" > "$rec/argv"
previous=
for arg do
  if [ "$previous" = "--output-last-message" ]; then printf 'done\n' > "$arg"; fi
  previous=$arg
  case "$arg" in
    hooks.*=*)
      # The fixture's marker commands have no TOML escapes. Rust separately
      # parses and checks the complete override that was sent to this binary.
      marker=$(printf '%s\n' "$arg" | sed -n 's/.*command = "\(touch codex-[a-z]*\)".*/\1/p')
      if [ -n "$marker" ]; then sh -c "$marker"; fi ;;
  esac
done
if [ "${AMPLIHACK_3457_RENDEZVOUS:-}" ] && [ ! -e "$AMPLIHACK_3457_RENDEZVOUS/probe-started" ]; then
  IFS= read -r release < "$AMPLIHACK_3457_RENDEZVOUS/release"
fi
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
fn claude_preserves_exec_arguments_and_matching_conditions() {
    let fixture = Fixture::new();
    let first = json!({"type": "command", "command": "printf", "args": ["first"]});
    let second = json!({"type": "command", "command": "printf", "args": ["second"]});
    let conditional = json!({
        "type": "command", "command": "printf", "args": ["first"], "if": "Bash(git *)"
    });
    fixture.write(&json!({"hooks": {"PostToolUse": [
        {"hooks": [first]},
        {"matcher": "*", "hooks": [first, second]},
        {"matcher": "", "hooks": [first, second, conditional]},
        {"matcher": "Bash", "hooks": [first, second, conditional, first]},
        {"matcher": "Edit", "hooks": [first]},
        {"matcher": "Bash", "hooks": [second]}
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
            json!({"matcher": "*", "hooks": [second]}),
            json!({"matcher": "", "hooks": [conditional]}),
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
fn docker_launch_validates_and_mounts_the_hook_settings_from_the_host() {
    let fixture = Fixture::new();
    let docker_record = fixture.guide.root.join("docker-run");
    write_executable(
        &fixture.guide.tools.join("docker"),
        r#"#!/bin/sh
set -eu
case "$1" in
  info) exit 0 ;;
  images) printf '%s\n' fixture-image; exit 0 ;;
  run) shift ;;
  *) exit 1 ;;
esac
printf '%s\n' "$@" > "$DOCKER_RECORD"
mount=
settings=
omissions=
log_path=
while [ "$#" -gt 0 ]; do
  case "$1" in
    --mount)
      shift
      case "$1" in
        *,readonly) mount=$1 ;;
        *) omissions=$1 ;;
      esac ;;
    AMPLIHACK_EXTRA_HOOKS_FILE=*)
      [ -z "$settings" ]
      settings=${1#*=}
      ;;
    AMPLIHACK_RECIPE_LOG=*) log_path=${1#*=} ;;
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
jq -e '. == {"hooks":{"PostToolUse":[{"hooks":[{"type":"command","command":"echo mounted"}]}]}}' "$source"
if [ -n "$omissions" ]; then
  case "$omissions" in
    type=bind,\"source=*\",target="$log_path") ;;
    *) exit 1 ;;
  esac
  source=${omissions#type=bind,\"source=}
  source=${source%%\"*}
  printf '%s\n' 'Codex docked Notification' >> "$source"
fi
"#,
        0o700,
    );
    let launch = |source: &Path, log: Option<&Path>| {
        let mut command = fixture.command(&["claude", "--docker", "--", "-p", "direct"]);
        command
            .env(SETTING, source)
            .env("DOCKER_RECORD", &docker_record)
            .env("ORIGINAL_SETTINGS", &fixture.source);
        if let Some(path) = log {
            command.env("AMPLIHACK_RECIPE_LOG", path);
        }
        fixture.guide.run_with_stdin(command, None)
    };

    fixture.write(&json!({"hooks": {"PostToolUse": [{"hooks": [handler("echo mounted")]}]}}));
    fs::set_permissions(&fixture.source, fs::Permissions::from_mode(0o622)).unwrap();
    let refused = launch(&fixture.source, None);
    assert!(!refused.status.success(), "{}", show(&refused));
    assert!(stderr(&refused).contains("writable"), "{}", show(&refused));
    assert!(!docker_record.exists());

    fs::set_permissions(&fixture.source, fs::Permissions::from_mode(0o600)).unwrap();
    for source in [
        fixture.source.as_path(),
        Path::new(fixture.source.file_name().unwrap()),
    ] {
        let output = launch(source, None);
        assert!(output.status.success(), "{}", show(&output));
        let args = fs::read_to_string(&docker_record).unwrap();
        assert!(args.contains("AMPLIHACK_EXTRA_HOOKS_FILE=/run/"), "{args}");
        assert!(
            !args.contains(&format!("{SETTING}={}", source.display())),
            "{args}"
        );
    }
    let log = fixture.guide.root.join("host-recipe.log");
    let output = launch(&fixture.source, Some(&log));
    assert!(output.status.success(), "{}", show(&output));
    let args = fs::read_to_string(&docker_record).unwrap();
    assert!(
        !args.contains(&format!("AMPLIHACK_RECIPE_LOG={}", log.display())),
        "{args}"
    );
    let notice = fs::read_to_string(log).unwrap();
    assert_eq!(notice.trim_end(), "Codex docked Notification");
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
        "hooks": {"SessionStart": [{"hooks": [handler(START)]}]}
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
#[cfg(target_os = "linux")]
fn codex_omits_an_oversized_event_and_starts_with_the_other_hooks() {
    let fixture = Fixture::new();
    write_executable(&fixture.guide.tools.join("codex"), CODEX, 0o700);
    // SAFETY: sysconf only reads the current page size.
    let page_size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    assert!(page_size > 0);
    let filler = "a".repeat(180);
    let mut oversized: Vec<_> = (0..page_size as usize * 32 / filler.len() + 1)
        .map(|index| handler(&format!("echo {index} {filler}")))
        .collect();
    oversized.push(json!({"type": "command", "command": "echo skipped", "args": ["filtered"]}));
    fixture.write(&json!({"hooks": {
        "PostToolUse": [{"hooks": oversized}],
        "SessionStart": [{"hooks": [handler("echo small-extra")]}]
    }}));
    let mut command = fixture.command(&["codex", "--", "exec", "-c", "hooks.PostToolUse=[]", "-"]);
    let log = fixture.guide.root.join("recipe.log");
    command
        .env(SETTING, &fixture.source)
        .env("AMPLIHACK_RECIPE_LOG", &log);

    let output = fixture
        .guide
        .run_with_stdin(command, Some(b"test prompt\n"));
    assert!(output.status.success(), "{}", show(&output));
    let captures = fixture.captures();
    assert_eq!(captures.len(), 1);
    let argv = fs::read_to_string(captures[0].join("argv")).unwrap();
    assert_eq!(
        argv.split('\0')
            .filter(|arg| arg.starts_with("hooks.PostToolUse="))
            .collect::<Vec<_>>(),
        ["hooks.PostToolUse=[]"]
    );
    assert!(
        argv.split('\0')
            .any(|arg| arg.starts_with("hooks.SessionStart=") && arg.contains("echo small-extra"))
    );
    let notice = fs::read_to_string(log).unwrap();
    assert_eq!(notice.lines().count(), 1, "{notice}");
    assert!(notice.contains("events=PostToolUse;"), "{notice}");
    assert!(notice.contains("argument limit"), "{notice}");
}

#[test]
#[cfg(target_os = "linux")]
fn codex_retries_with_caller_arguments_when_the_combined_argv_exceeds_the_limit() {
    use std::os::unix::process::CommandExt;

    let fixture = Fixture::new();
    write_executable(&fixture.guide.tools.join("codex"), CODEX, 0o700);
    let filler = "a".repeat(180);
    let hooks: Vec<_> = (0..550)
        .map(|index| handler(&format!("echo {index} {filler}")))
        .collect();
    let events = [
        "PermissionRequest",
        "PostCompact",
        "PostToolUse",
        "PreCompact",
        "PreToolUse",
        "SessionStart",
        "Stop",
        "SubagentStart",
        "SubagentStop",
        "UserPromptSubmit",
    ];
    let settings: serde_json::Map<_, _> = events
        .iter()
        .map(|event| (event.to_string(), json!([{"hooks": hooks}])))
        .collect();
    fixture.write(&json!({"hooks": settings}));
    let mut command = fixture.command(&["codex", "--", "exec", "-c", "hooks.PostToolUse=[]", "-"]);
    let log = fixture.guide.root.join("recipe.log");
    command
        .env(SETTING, &fixture.source)
        .env("AMPLIHACK_RECIPE_LOG", &log);
    // SAFETY: setrlimit is async-signal-safe and changes only the spawned
    // launcher's limits. A 4 MiB stack leaves a 1 MiB argv+env budget.
    // Each override fits in one argument, but together they exceed 1 MiB.
    unsafe {
        command.pre_exec(|| {
            let limit = libc::rlimit {
                rlim_cur: 4 * 1024 * 1024,
                rlim_max: 4 * 1024 * 1024,
            };
            if libc::setrlimit(libc::RLIMIT_STACK, &limit) == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }

    let output = fixture
        .guide
        .run_with_stdin(command, Some(b"test prompt\n"));
    assert!(output.status.success(), "{}", show(&output));
    let captures = fixture.captures();
    assert_eq!(captures.len(), 1);
    let argv = fs::read_to_string(captures[0].join("argv")).unwrap();
    assert_eq!(
        argv.split('\0')
            .filter(|arg| arg.starts_with("hooks."))
            .collect::<Vec<_>>(),
        ["hooks.PostToolUse=[]"]
    );
    assert_eq!(
        fs::read_to_string(captures[0].join("prompt")).unwrap(),
        "test prompt\n"
    );
    let notice = fs::read_to_string(log).unwrap();
    assert_eq!(notice.lines().count(), 1, "{notice}");
    assert!(
        notice.contains(&format!("events={};", events.join(","))),
        "{notice}"
    );
    assert!(notice.contains("argument limit"), "{notice}");
}

#[test]
fn codex_dispatches_supported_hooks_without_changing_the_guidance_check() {
    let fixture = Fixture::new();
    write_executable(&fixture.guide.tools.join("codex"), CODEX, 0o700);
    let own_post = handler("bin/hook post-tool-use");
    let own_prompt = handler("bin/hook user-prompt");
    let own = json!({"hooks": {
        "PostToolUse": [{"hooks": [own_post]}],
        "UserPromptSubmit": [{"hooks": [own_prompt]}]
    }});
    let own_path = fixture.guide.codex_home.join("hooks.json");
    let recipe_log = fixture.guide.root.join("recipe.log");
    let launch = |run_id: &str, version: &str, options: &[&str]| {
        let guidance = fixture.guide.make_run(run_id, run_id).join("guidance");
        let mut args = vec!["codex", "--", "exec"];
        args.extend_from_slice(options);
        args.push("-");
        let mut command = fixture.command(&args);
        command
            .env("AMPLIHACK_AGENT_BINARY", "codex")
            .env("AMPLIHACK_RECIPE_RUN_ID", run_id)
            .env("AMPLIHACK_RUN_GUIDANCE_DIRS", &guidance)
            .env("AMPLIHACK_RECIPE_LOG", &recipe_log)
            .env("FIXTURE_CODEX_VERSION", version)
            .env(SETTING, &fixture.source);
        let output = fixture
            .guide
            .run_with_stdin(command, Some(b"test prompt\n"));
        assert!(output.status.success(), "{}", show(&output));
        let captures = fixture.captures();
        assert_eq!(captures.len(), 1, "{}", show(&output));
        let step = fs::read_to_string(captures[0].join("step-id"))
            .unwrap()
            .trim_end()
            .to_owned();
        let argv = fs::read_to_string(captures[0].join("argv")).unwrap();
        fs::remove_dir_all(&captures[0]).unwrap();
        let mut overrides = toml::Table::new();
        for word in argv.split('\0') {
            let arg = word
                .strip_prefix("--config=")
                .or_else(|| word.strip_prefix("-c"))
                .unwrap_or(word);
            if arg.starts_with("hooks=") {
                overrides = toml::from_str::<toml::Table>(arg).unwrap();
            } else if arg.starts_with("hooks.") {
                let mut incoming = toml::from_str::<toml::Table>(arg).unwrap();
                if let Some(table) = overrides.get_mut("hooks") {
                    table.as_table_mut().unwrap().extend(
                        incoming
                            .remove("hooks")
                            .unwrap()
                            .as_table()
                            .unwrap()
                            .clone(),
                    );
                } else {
                    overrides = incoming;
                }
            }
        }
        let records = fixture.guide.log(&guidance);
        (step, overrides, records)
    };

    let start_command = "touch codex-start";
    let post_command = "touch codex-post";
    let quoted = "printf '%s\\n' \"a line\"\ntrue";
    fixture.write(&json!({"hooks": {
        "SessionStart": [{"hooks": [handler(start_command), handler(start_command)]}],
        "PostToolUse": [
            {"hooks": [own_post]},
            {"matcher": "Bash", "hooks": [handler(post_command)]}
        ],
        "UserPromptSubmit": [{"hooks": [handler(quoted)]}],
        "Notification": [{"hooks": [handler("touch codex-notification")]}]
    }}));
    private_file(&own_path, own.to_string());
    let (step, overrides, records) = launch("codex-supported", "0.166.0", &[]);
    let hooks = &overrides["hooks"];
    assert_eq!(
        hooks["SessionStart"][0]["hooks"].as_array().unwrap().len(),
        1
    );
    assert_eq!(
        hooks["SessionStart"][0]["hooks"][0]["command"].as_str(),
        Some(start_command)
    );
    assert_eq!(hooks["PostToolUse"][0]["matcher"].as_str(), Some("Bash"));
    assert_eq!(
        hooks["PostToolUse"][0]["hooks"][0]["command"].as_str(),
        Some(post_command)
    );
    assert_eq!(
        hooks["PostToolUse"][0]["hooks"].as_array().unwrap().len(),
        1
    );
    assert_eq!(
        hooks["UserPromptSubmit"][0]["hooks"][0]["command"].as_str(),
        Some(quoted)
    );
    assert!(hooks.get("Notification").is_none());
    assert!(fixture.guide.root.join("codex-start").is_file());
    assert!(fixture.guide.root.join("codex-post").is_file());
    assert!(!fixture.guide.root.join("codex-notification").exists());
    assert_eq!(fs::read_to_string(&own_path).unwrap(), own.to_string());
    assert!(
        records
            .iter()
            .any(|r| r["event"] == "guidance_step_hooked" && r["step_id"] == step)
    );
    let log = fs::read_to_string(&recipe_log).unwrap();
    let notices: Vec<_> = log.lines().filter(|line| line.contains(&step)).collect();
    assert_eq!(notices.len(), 1);
    assert!(notices[0].contains("Notification"));
    assert!(!notices[0].contains("SessionStart"));

    let (_, overrides, _) = launch(
        "codex-caller-settings",
        "0.166.0",
        &[
            r#"--config=hooks={SessionStart=[{hooks=[{type="command",command="echo caller"},{type="command",command="touch codex-start"}]}]}"#,
            r#"-chooks.PostToolUse=[{hooks=[{type="command",command="echo post"}]}]"#,
        ],
    );
    let hooks = &overrides["hooks"];
    let start = hooks["SessionStart"].as_array().unwrap();
    assert_eq!(start.len(), 1);
    let caller = start[0]["hooks"].as_array().unwrap();
    assert_eq!(caller.len(), 2);
    assert_eq!(caller[0]["command"].as_str(), Some("echo caller"));
    assert_eq!(caller[1]["command"].as_str(), Some(start_command));
    let post = hooks["PostToolUse"].as_array().unwrap();
    assert_eq!(post.len(), 2);
    assert_eq!(post[0]["hooks"][0]["command"].as_str(), Some("echo post"));
    assert_eq!(post[1]["hooks"][0]["command"].as_str(), Some(post_command));

    // Extra hooks with the names recognized by the guidance check are not
    // evidence that amplihack's own hooks are present.
    fs::remove_file(&own_path).unwrap();
    fixture.write(&own);
    let (step, overrides, records) = launch("codex-extra-only", "0.147.0", &[]);
    assert_eq!(overrides["hooks"].as_table().unwrap().len(), 2);
    assert!(
        records
            .iter()
            .any(|r| r["event"] == "guidance_step_unhooked" && r["step_id"] == step)
    );
    assert!(!fs::read_to_string(&recipe_log).unwrap().contains(&step));

    let (step, overrides, _) = launch("codex-disabled", "0.166.0", &["--disable", "hooks"]);
    assert!(overrides.is_empty());
    let log = fs::read_to_string(&recipe_log).unwrap();
    let notices: Vec<_> = log.lines().filter(|line| line.contains(&step)).collect();
    assert_eq!(notices.len(), 1);
    assert!(notices[0].contains("PostToolUse") && notices[0].contains("UserPromptSubmit"));

    let (step, overrides, _) = launch("codex-legacy", "0.98.0", &[]);
    assert!(overrides.is_empty());
    let log = fs::read_to_string(&recipe_log).unwrap();
    let notices: Vec<_> = log.lines().filter(|line| line.contains(&step)).collect();
    assert_eq!(notices.len(), 1);
    assert!(notices[0].contains("UserPromptSubmit"));

    private_file(
        &fixture.guide.codex_home.join("config.toml"),
        "[features]\nhooks = false\n",
    );
    let (step, overrides, _) = launch("codex-enabled", "0.166.0", &["--enable", "hooks"]);
    assert_eq!(overrides["hooks"].as_table().unwrap().len(), 2);
    assert!(!fs::read_to_string(&recipe_log).unwrap().contains(&step));

    let project = fixture.guide.root.join("trusted-project");
    crate::support::git_fixture::init_with_commit(&project);
    let project_arg = project.to_str().unwrap();
    let config = fixture.guide.codex_home.join("config.toml");
    let project_config = project.join(".codex/config.toml");
    let profile = fixture.guide.codex_home.join("fixture.config.toml");
    let trust = format!("[projects.\"{project_arg}\"]\ntrust_level = 'trusted'\n");
    private_file(&config, format!("[features]\nhooks = false\n{trust}"));
    private_file(&profile, "[features]\nhooks = true\n");
    let (step, overrides, _) = launch("codex-profile-enabled", "0.166.0", &["-pfixture"]);
    assert_eq!(overrides["hooks"].as_table().unwrap().len(), 2);
    assert!(!fs::read_to_string(&recipe_log).unwrap().contains(&step));

    private_file(&project_config, "[features]\nhooks = false\n");
    let project_args = ["--profile", "fixture", "-C", project_arg];
    let (step, overrides, _) = launch("codex-project-disabled", "0.166.0", &project_args);
    assert!(overrides.is_empty());
    let log = fs::read_to_string(&recipe_log).unwrap();
    let notices: Vec<_> = log.lines().filter(|line| line.contains(&step)).collect();
    assert_eq!(notices.len(), 1);
    assert!(notices[0].contains("PostToolUse") && notices[0].contains("UserPromptSubmit"));

    private_file(
        &config,
        format!(
            "[features]\nhooks = true\n{trust}\n[[hooks.PostToolUse]]\n\
             hooks = [{{type = 'command', command = 'bin/hook post-tool-use'}}]\n"
        ),
    );
    private_file(&profile, "[features]\nhooks = false\n");
    let (step, overrides, _) = launch("codex-profile-disabled", "0.166.0", &["--profile=fixture"]);
    assert!(overrides.is_empty());
    assert!(fs::read_to_string(&recipe_log).unwrap().contains(&step));

    private_file(
        &project_config,
        "[features]\nhooks = true\n\
         [[hooks.UserPromptSubmit]]\n\
         hooks = [{type = 'command', command = 'bin/hook user-prompt'}]\n",
    );
    let (step, overrides, _) = launch("codex-project-inline", "0.166.0", &project_args);
    assert!(overrides.is_empty());
    assert!(!fs::read_to_string(&recipe_log).unwrap().contains(&step));

    // An untrusted checkout contributes neither its feature switch nor hooks.
    private_file(
        &config,
        "[features]\nhooks = false\n\
         [[hooks.PostToolUse]]\n\
         hooks = [{type = 'command', command = 'bin/hook post-tool-use'}]\n",
    );
    let (step, overrides, _) = launch(
        "codex-untrusted-project",
        "0.166.0",
        &["--enable", "hooks", "--cd", project_arg],
    );
    assert_eq!(overrides["hooks"].as_table().unwrap().len(), 1);
    assert!(overrides["hooks"].get("UserPromptSubmit").is_some());
    assert!(!fs::read_to_string(&recipe_log).unwrap().contains(&step));

    private_file(
        &own_path,
        json!({"hooks": {"PostToolUse": [{"hooks": [handler("bin/hook post-tool-use")]}]}})
            .to_string(),
    );
    let post_key = format!("{}:post_tool_use:0:0", own_path.display());
    let prompt_key = format!("{}:user_prompt_submit:0:0", profile.display());
    private_file(
        &config,
        format!("[hooks.state.'{post_key}']\nenabled = false\n"),
    );
    private_file(
        &profile,
        format!(
            "[[hooks.UserPromptSubmit]]\n\
            hooks = [{{type = 'command', command = 'bin/hook user-prompt'}}]\n\
            [hooks.state.'{prompt_key}']\nenabled = false\n"
        ),
    );
    let (step, overrides, _) = launch(
        "codex-profile-hook-state",
        "0.166.0",
        &["--profile=fixture"],
    );
    assert_eq!(
        overrides["hooks"]["PostToolUse"][0]["hooks"][0]["command"].as_str(),
        Some("bin/hook post-tool-use")
    );
    assert_eq!(
        overrides["hooks"]["UserPromptSubmit"][0]["hooks"][0]["command"].as_str(),
        Some("bin/hook user-prompt")
    );
    assert!(!fs::read_to_string(&recipe_log).unwrap().contains(&step));

    let reenable = format!("hooks.state={{'{post_key}'={{enabled=true}}}}");
    let (step, overrides, _) = launch(
        "codex-profile-hook-reenabled",
        "0.166.0",
        &["--profile=fixture", "-c", &reenable],
    );
    assert!(overrides["hooks"].get("PostToolUse").is_none());
    assert!(overrides["hooks"].get("UserPromptSubmit").is_some());
    assert!(!fs::read_to_string(&recipe_log).unwrap().contains(&step));

    let (step, overrides, _) = launch(
        "codex-session-hook-state",
        "0.166.0",
        &[
            "--profile=fixture",
            "-c",
            r#"hooks.PostToolUse=[{hooks=[{type="command",command="bin/hook post-tool-use"}]}]"#,
            "-c",
            "hooks.state={'/<session-flags>/config.toml:post_tool_use:0:0'={enabled=false}}",
        ],
    );
    let post = overrides["hooks"]["PostToolUse"].as_array().unwrap();
    assert_eq!(post.len(), 2);
    for group in post {
        assert_eq!(
            group["hooks"][0]["command"].as_str(),
            Some("bin/hook post-tool-use")
        );
    }
    assert!(!fs::read_to_string(&recipe_log).unwrap().contains(&step));

    fixture.write(&json!({"hooks": {
        "PostToolUse": [
            {"matcher": " Edit, Write ", "hooks": [handler("touch codex-edits")]},
            {"matcher": "Edit | Write", "hooks": [handler("touch codex-edits")]},
            {"matcher": "^mcp__tool[0-9]{1,2}$", "hooks": [handler("echo regex")]},
            {"matcher": "^(?=Edit)Edit$", "hooks": [handler("touch codex-lookahead")]},
            {"matcher": r"^tool\d$", "hooks": [handler("touch codex-shorthand")]}
        ],
        "Stop": [{"matcher": "ignored(?=pattern)", "hooks": [handler("echo stop")]}]
    }}));
    let (step, overrides, _) = launch("codex-matcher-translation", "0.166.0", &[]);
    let post = overrides["hooks"]["PostToolUse"].as_array().unwrap();
    assert_eq!(post.len(), 2);
    assert_eq!(post[0]["matcher"].as_str(), Some("Edit|Write"));
    assert_eq!(
        post[0]["hooks"][0]["command"].as_str(),
        Some("touch codex-edits")
    );
    assert_eq!(post[1]["matcher"].as_str(), Some("^mcp__tool[0-9]{1,2}$"));
    assert_eq!(post[1]["hooks"][0]["command"].as_str(), Some("echo regex"));
    let stop = &overrides["hooks"]["Stop"][0];
    assert!(stop.get("matcher").is_none());
    assert_eq!(stop["hooks"][0]["command"].as_str(), Some("echo stop"));
    let log = fs::read_to_string(&recipe_log).unwrap();
    let notices: Vec<_> = log.lines().filter(|line| line.contains(&step)).collect();
    assert_eq!(notices.len(), 1);
    assert!(notices[0].contains("PostToolUse"));

    fixture.write(&json!({"hooks": {"SessionEnd": [
        {"matcher": "logout", "hooks": [handler("echo logout")]},
        {"matcher": "ther", "hooks": [handler("echo partial name")]},
        {"matcher": "^logout$", "hooks": [handler("echo logout regex")]},
        {"matcher": "other", "hooks": [handler("echo other")]},
        {"matcher": "^oth.r$", "hooks": [handler("echo other regex")]},
        {"matcher": "logout|other", "hooks": [handler("echo allowed reason")]}
    ]}}));
    let (step, overrides, _) = launch("codex-end-reasons", "0.166.0", &[]);
    let end = overrides["hooks"]["SessionEnd"].as_array().unwrap();
    assert_eq!(end.len(), 3);
    for (group, (matcher, command)) in end.iter().zip([
        ("other", "echo other"),
        ("^oth.r$", "echo other regex"),
        ("logout|other", "echo allowed reason"),
    ]) {
        assert_eq!(group["matcher"].as_str(), Some(matcher));
        assert_eq!(group["hooks"][0]["command"].as_str(), Some(command));
    }
    let log = fs::read_to_string(&recipe_log).unwrap();
    let notices: Vec<_> = log.lines().filter(|line| line.contains(&step)).collect();
    assert_eq!(notices.len(), 1);
    assert!(notices[0].contains("SessionEnd"));

    fixture.write(&json!({"hooks": {"SessionStart": [
        {"hooks": [handler("echo duplicate"), handler("echo duplicate")]},
        {"hooks": [handler("echo disabled group")]},
        {"hooks": [handler("touch codex-later")]}
    ]}}));
    let state = concat!(
        "hooks.state={",
        "'/<session-flags>/config.toml:session_start:0:0'={enabled=false},",
        "'/<session-flags>/config.toml:session_start:1:0'={enabled=false}}",
    );
    let (step, overrides, _) = launch("codex-disabled-extra-slots", "0.166.0", &["-c", state]);
    let start = overrides["hooks"]["SessionStart"].as_array().unwrap();
    assert_eq!(start.len(), 3);
    let first = start[0]["hooks"].as_array().unwrap();
    assert_eq!(first.len(), 2);
    assert_eq!(first[0]["command"].as_str(), Some("echo duplicate"));
    assert_eq!(first[1]["command"].as_str(), Some("echo duplicate"));
    assert_eq!(
        start[1]["hooks"][0]["command"].as_str(),
        Some("echo disabled group")
    );
    assert_eq!(
        start[2]["hooks"][0]["command"].as_str(),
        Some("touch codex-later")
    );
    assert!(fixture.guide.root.join("codex-later").is_file());
    let log = fs::read_to_string(&recipe_log).unwrap();
    let notices: Vec<_> = log.lines().filter(|line| line.contains(&step)).collect();
    assert_eq!(notices.len(), 1);
    assert!(notices[0].contains("SessionStart"));

    fixture.write(&json!({"hooks": {"SessionStart": "invalid"}}));
    let mut invalid = fixture.command(&["codex", "--", "exec", "--disable", "hooks", "-"]);
    invalid
        .env("AMPLIHACK_AGENT_BINARY", "codex")
        .env("FIXTURE_CODEX_VERSION", "0.166.0")
        .env(SETTING, &fixture.source);
    let output = fixture.guide.run_with_stdin(invalid, None);
    assert!(!output.status.success(), "{}", show(&output));
    assert!(stderr(&output).contains(&fixture.source.display().to_string()));
    assert!(fixture.captures().is_empty());
}

#[test]
fn codex_deduplicates_active_plugin_hooks_and_keeps_distinct_matchers() {
    let fixture = Fixture::new();
    write_executable(&fixture.guide.tools.join("codex"), CODEX, 0o700);
    let existing = "echo native-hook";
    let home = &fixture.guide.codex_home;
    private_file(
        &home.join("config.toml"),
        "[plugins.'demo@local']\nenabled = true\n",
    );
    let plugin = home.join("plugins/cache/local/demo/1.0.0");
    private_file(
        &plugin.join(".codex-plugin/plugin.json"),
        r#"{"name":"demo"}"#,
    );
    private_file(
        &plugin.join("hooks/hooks.json"),
        json!({"hooks": {"PostToolUse": [{"matcher": "Bash", "hooks": [handler(existing)]}]}})
            .to_string(),
    );
    fixture.write(&json!({"hooks": {"PostToolUse": [
        {"matcher": "Bash", "hooks": [handler(existing)]},
        {"matcher": "Edit", "hooks": [handler(existing)]}
    ]}}));
    let launch = |run_id: &str, retained_matcher: &str| {
        let guidance = fixture.guide.make_run(run_id, run_id).join("guidance");
        let mut command = fixture.command(&["codex", "--", "exec", "-"]);
        command
            .env(SETTING, &fixture.source)
            .env("AMPLIHACK_AGENT_BINARY", "codex")
            .env("AMPLIHACK_RECIPE_RUN_ID", run_id)
            .env("AMPLIHACK_RUN_GUIDANCE_DIRS", guidance);
        let output = fixture
            .guide
            .run_with_stdin(command, Some(b"test prompt\n"));
        assert!(output.status.success(), "{}", show(&output));
        let captures = fixture.captures();
        assert_eq!(captures.len(), 1, "{}", show(&output));
        let argv = fs::read_to_string(captures[0].join("argv")).unwrap();
        fs::remove_dir_all(&captures[0]).unwrap();
        let event = argv
            .split('\0')
            .find(|arg| arg.starts_with("hooks.PostToolUse="))
            .unwrap();
        let overrides = event.parse::<toml::Table>().unwrap();
        let groups = overrides["hooks"]["PostToolUse"].as_array().unwrap();
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0]["matcher"].as_str(), Some(retained_matcher));
        assert_eq!(groups[0]["hooks"][0]["command"].as_str(), Some(existing));
    };
    launch("codex-native-hooks", "Edit");

    private_file(
        &plugin.join("plugin.json"),
        json!({
            "$schema": "https://agent-plugins.org/schemas/1.0.0/plugin.schema.json",
            "name": "demo",
            "extensions": {"com.openai": {"hooks": "./hooks/active.json"}}
        })
        .to_string(),
    );
    private_file(
        &plugin.join("hooks/active.json"),
        json!({"hooks": {"PostToolUse": [{"matcher": "Edit", "hooks": [handler(existing)]}]}})
            .to_string(),
    );
    launch("codex-portable-hooks", "Bash");
}

#[test]
fn codex_exec_starts_without_waiting_for_a_partial_app_server_reply() {
    let fixture = Fixture::new();
    write_executable(&fixture.guide.tools.join("codex"), CODEX, 0o700);
    fixture.write(&json!({"hooks": {"PostToolUse": [{"hooks": [handler("echo extra")]}]}}));
    let release = fixture.guide.root.join("release");
    fifo_release::mkfifo(&release);
    let mut command = fixture.command(&["codex", "--", "exec", "-"]);
    command
        .env(SETTING, &fixture.source)
        .env("AMPLIHACK_AGENT_BINARY", "codex")
        .env("AMPLIHACK_3457_RENDEZVOUS", &fixture.guide.root)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut launcher = fifo_release::start(command, &release, "Codex exec");
    assert!(!fixture.guide.root.join("probe-started").exists());
    let captures = fixture.captures();
    assert_eq!(captures.len(), 1);
    let argv = fs::read_to_string(captures[0].join("argv")).unwrap();
    assert!(
        argv.split('\0')
            .any(|arg| { arg.starts_with("hooks.PostToolUse=") && arg.contains("echo extra") }),
        "{argv}"
    );
    let output = launcher.finish();
    assert!(output.status.success(), "{}", show(&output));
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
printf '%s\n' done
"#,
            0o700,
        );
        fixture.write(&json!({"hooks": {
            "Notification": [{"hooks": [handler("touch unsupported-hook")]}]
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
        if refuse_append {
            let output = stderr(&output);
            let notices: Vec<_> = output
                .lines()
                .filter(|line| {
                    line.contains(step)
                        && line.contains("Notification")
                        && line.to_ascii_lowercase().contains("symlink")
                })
                .collect();
            assert_eq!(notices.len(), 1, "{output}");
            assert_eq!(fs::read_to_string(&target).unwrap(), "original log\n");
            assert!(!project.join("unsupported-hook").exists());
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
        assert!(!project.join("unsupported-hook").exists());
    }
}
