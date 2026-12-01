//! #3547: an install does not stop the Claude steps of a run that started
//! before it and sets an extra hooks file. The run's `amplihack` is a copy in
//! a directory of its own, with a hooks binary of its own release beside it,
//! and the install stamp reads a version above it. The installed hooks binary
//! is `$HOME/.local/bin/amplihack-hooks`. `AMPLIHACK_HOME` and `CODEX_HOME`
//! are unset, so the amplihack home is the fixture's `$HOME/.amplihack`.

#![cfg(unix)]

use crate::support::amplihack_bin::amplihack_bin;
use crate::support::exec_stub::{copy_executable, write_executable};
use crate::support::recipe_guide::{BINARY_VERSION, GuideFixture, private_dir, private_file, show};
use serde_json::{Value, json};
use std::fs;
use std::path::PathBuf;
use std::process::Output;

// Records the launch's arguments and the first `--settings` file. A version
// probe writes nothing.
const CLAUDE: &str = r#"#!/bin/sh
set -eu
if [ "$1" = "--version" ]; then
  printf '%s\n' '2.1.319 (Claude Code)'
  exit 0
fi
printf '%s\0' "$@" > "$RECORD_DIR/argv"
prev=
for arg do
  if [ "$prev" = "--settings" ]; then cp "$arg" "$RECORD_DIR/settings.json"; break; fi
  prev=$arg
done
"#;

const HOOKS: &str = "#!/bin/sh\nexit 0\n";
const SHARED: &str = "{\"hooks\": {}}\n";
const CLAUDE_SETTINGS: &str = "{\"theme\": \"dark\"}\n";

struct Fixture {
    guide: GuideFixture,
    amplihack: PathBuf,
    installed: PathBuf,
    shared: PathBuf,
    claude_settings: PathBuf,
    extra: PathBuf,
}

impl Fixture {
    /// With `hooks`, a hooks binary is beside the copy and one is installed;
    /// without, there is none. The stamp starts above the binary's version.
    fn new(hooks: bool) -> Self {
        let guide = GuideFixture::new();
        write_executable(&guide.tools.join("claude"), CLAUDE, 0o700);
        let own_release = guide.root.join("release").join("bin");
        private_dir(&own_release);
        let amplihack = own_release.join("amplihack");
        copy_executable(&amplihack_bin(), &amplihack);
        let installed = guide.home.join(".local/bin/amplihack-hooks");
        if hooks {
            write_executable(&own_release.join("amplihack-hooks"), HOOKS, 0o700);
            private_dir(installed.parent().unwrap());
            write_executable(&installed, HOOKS, 0o700);
        }
        let shared = guide
            .home
            .join(".amplihack/runtime/launch-hooks-settings.json");
        private_file(&shared, SHARED);
        let claude_settings = guide.claude_config.join("settings.json");
        private_file(&claude_settings, CLAUDE_SETTINGS);
        let extra = guide.root.join("extra-hooks.json");
        private_file(
            &extra,
            json!({"hooks": {"PostToolUse": [extra_group()]}}).to_string(),
        );
        let fixture = Self {
            guide,
            amplihack,
            installed,
            shared,
            claude_settings,
            extra,
        };
        fixture.stamp(true);
        fixture
    }

    /// Writes an install stamp above the binary's version, or equal to it.
    fn stamp(&self, newer: bool) {
        let version = if newer {
            let major: u64 = BINARY_VERSION.split('.').next().unwrap().parse().unwrap();
            format!("{}.0.0", major + 1)
        } else {
            BINARY_VERSION.to_string()
        };
        private_file(
            &self.guide.home.join(".amplihack/.installed-version"),
            format!("{version}\n"),
        );
    }

    fn launch(&self, with_extra: bool) -> Output {
        for record in ["argv", "settings.json"] {
            let _ = fs::remove_file(self.guide.records.join(record));
        }
        let mut command = self
            .guide
            .amplihack_at(&self.amplihack, &["claude", "-p", "step"]);
        command
            .env_remove("AMPLIHACK_HOME")
            .env_remove("CODEX_HOME");
        if with_extra {
            command.env("AMPLIHACK_EXTRA_HOOKS_FILE", &self.extra);
        }
        self.guide.run_with_stdin(command, None)
    }

    /// The launch's arguments, or `None` when the stub was not launched.
    fn argv(&self) -> Option<Vec<Vec<u8>>> {
        let bytes = fs::read(self.guide.records.join("argv")).ok()?;
        Some(
            bytes
                .split(|b| *b == 0)
                .filter(|a| !a.is_empty())
                .map(<[u8]>::to_vec)
                .collect(),
        )
    }

    fn settings(&self) -> Value {
        serde_json::from_slice(&fs::read(self.guide.records.join("settings.json")).unwrap())
            .unwrap()
    }

    fn assert_shared_files_unchanged(&self) {
        assert_eq!(fs::read_to_string(&self.shared).unwrap(), SHARED);
        assert_eq!(
            fs::read_to_string(&self.claude_settings).unwrap(),
            CLAUDE_SETTINGS
        );
    }

    /// The settings file was passed, holds the extra handlers, and every
    /// amplihack hook in it runs the installed hooks binary.
    fn assert_installed_hooks_with_extra(&self, output: &Output) -> Value {
        assert!(output.status.success(), "{}", show(output));
        assert!(passes_settings(&self.argv().unwrap()));
        let settings = self.settings();
        assert!(
            settings["hooks"]["PostToolUse"]
                .as_array()
                .unwrap()
                .contains(&extra_group()),
            "{settings}"
        );
        let binaries = hook_binaries(&settings);
        assert!(!binaries.is_empty(), "{settings}");
        assert!(
            binaries.iter().all(|b| *b == self.installed),
            "{binaries:?}"
        );
        settings
    }
}

fn extra_group() -> Value {
    json!({"matcher": "Bash", "hooks": [{"type": "command", "command": "extra-hook-3547"}]})
}

fn passes_settings(argv: &[Vec<u8>]) -> bool {
    argv.iter()
        .any(|a| a == b"--settings" || a.starts_with(b"--settings="))
}

/// The hooks binary of every amplihack hook command in `settings`.
fn hook_binaries(settings: &Value) -> Vec<PathBuf> {
    let mut binaries = Vec::new();
    for groups in settings["hooks"].as_object().unwrap().values() {
        for group in groups.as_array().unwrap() {
            for hook in group["hooks"].as_array().unwrap() {
                let command = hook["command"].as_str().unwrap();
                let bin = command.split(' ').next().unwrap().trim_matches('"');
                if bin.ends_with("/amplihack-hooks") {
                    binaries.push(PathBuf::from(bin));
                }
            }
        }
    }
    binaries
}

#[test]
fn an_older_binary_with_extra_hooks_passes_what_a_current_binary_passes() {
    let fixture = Fixture::new(true);
    let older = fixture.assert_installed_hooks_with_extra(&fixture.launch(true));
    fixture.assert_shared_files_unchanged();
    fixture.stamp(false);
    let current = fixture.assert_installed_hooks_with_extra(&fixture.launch(true));
    assert_eq!(older, current);
}

#[test]
fn an_older_binary_without_extra_hooks_launches_without_settings() {
    let fixture = Fixture::new(true);
    let output = fixture.launch(false);
    assert!(output.status.success(), "{}", show(&output));
    assert!(!passes_settings(&fixture.argv().unwrap()));
    fixture.assert_shared_files_unchanged();
}

#[test]
fn an_older_binary_with_extra_hooks_and_no_hooks_binary_does_not_launch() {
    let fixture = Fixture::new(false);
    let output = fixture.launch(true);
    assert!(!output.status.success(), "{}", show(&output));
    assert!(fixture.argv().is_none(), "{}", show(&output));
    fixture.assert_shared_files_unchanged();
}

#[test]
fn a_current_binary_with_extra_hooks_uses_the_installed_hooks_binary() {
    let fixture = Fixture::new(true);
    fixture.stamp(false);
    fixture.assert_installed_hooks_with_extra(&fixture.launch(true));
}
