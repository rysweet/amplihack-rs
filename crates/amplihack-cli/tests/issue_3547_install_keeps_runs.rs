//! #3547: an install does not stop the Claude steps of a run that started
//! before it and sets an extra hooks file. The run's `amplihack` is a copy in
//! a release directory of its own, and the install stamp reads a version
//! above it. `AMPLIHACK_HOME` and `CODEX_HOME` are unset, so the amplihack
//! home is the fixture's `$HOME/.amplihack`.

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
    sibling: PathBuf,
    deployed: PathBuf,
    shared: PathBuf,
    claude_settings: PathBuf,
    extra: PathBuf,
}

impl Fixture {
    fn new(newer_stamp: bool, sibling: bool) -> Self {
        let guide = GuideFixture::new();
        write_executable(&guide.tools.join("claude"), CLAUDE, 0o700);
        let release = guide.root.join("release").join("bin");
        private_dir(&release);
        let amplihack = release.join("amplihack");
        copy_executable(&amplihack_bin(), &amplihack);
        let sibling_path = release.join("amplihack-hooks");
        if sibling {
            write_executable(&sibling_path, HOOKS, 0o700);
        }
        let deployed = guide.home.join(".local/bin/amplihack-hooks");
        private_dir(deployed.parent().unwrap());
        write_executable(&deployed, HOOKS, 0o700);
        let dot_amplihack = guide.home.join(".amplihack");
        let shared = dot_amplihack.join("runtime/launch-hooks-settings.json");
        private_file(&shared, SHARED);
        let claude_settings = guide.claude_config.join("settings.json");
        private_file(&claude_settings, CLAUDE_SETTINGS);
        if newer_stamp {
            let major: u64 = BINARY_VERSION.split('.').next().unwrap().parse().unwrap();
            private_file(
                &dot_amplihack.join(".installed-version"),
                format!("{}.0.0\n", major + 1),
            );
        }
        let extra = guide.root.join("extra-hooks.json");
        private_file(
            &extra,
            json!({"hooks": {"PostToolUse": [extra_group()]}}).to_string(),
        );
        Self {
            guide,
            amplihack,
            sibling: sibling_path,
            deployed,
            shared,
            claude_settings,
            extra,
        }
    }

    fn launch(&self, with_extra: bool) -> Output {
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

fn assert_extra_applied(settings: &Value) {
    let groups = settings["hooks"]["PostToolUse"].as_array().unwrap();
    assert!(groups.contains(&extra_group()), "{settings}");
}

#[test]
fn an_older_binary_with_extra_hooks_runs_them_with_its_own_hooks_binary() {
    let fixture = Fixture::new(true, true);
    let output = fixture.launch(true);
    assert!(output.status.success(), "{}", show(&output));
    assert!(passes_settings(&fixture.argv().unwrap()));
    let settings = fixture.settings();
    let binaries = hook_binaries(&settings);
    assert!(!binaries.is_empty(), "{settings}");
    assert!(
        binaries.iter().all(|b| *b == fixture.sibling),
        "{binaries:?}"
    );
    assert_extra_applied(&settings);
    fixture.assert_shared_files_unchanged();
}

#[test]
fn an_older_binary_without_extra_hooks_launches_without_settings() {
    let fixture = Fixture::new(true, true);
    let output = fixture.launch(false);
    assert!(output.status.success(), "{}", show(&output));
    assert!(!passes_settings(&fixture.argv().unwrap()));
    fixture.assert_shared_files_unchanged();
}

#[test]
fn an_older_binary_with_extra_hooks_and_no_hooks_binary_beside_it_does_not_launch() {
    let fixture = Fixture::new(true, false);
    let output = fixture.launch(true);
    assert!(!output.status.success(), "{}", show(&output));
    assert!(fixture.argv().is_none(), "{}", show(&output));
    fixture.assert_shared_files_unchanged();
}

#[test]
fn a_current_binary_with_extra_hooks_uses_the_deployed_hooks_binary() {
    let fixture = Fixture::new(false, true);
    let output = fixture.launch(true);
    assert!(output.status.success(), "{}", show(&output));
    assert!(passes_settings(&fixture.argv().unwrap()));
    let settings = fixture.settings();
    let binaries = hook_binaries(&settings);
    assert!(!binaries.is_empty(), "{settings}");
    assert!(
        binaries.iter().all(|b| *b == fixture.deployed),
        "{binaries:?}"
    );
    assert_extra_applied(&settings);
}
