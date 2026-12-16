//! Issue #3819: `gemini` is an agent binary on a par with `codex`.
//!
//! These tests run the real `amplihack agent-binary` under a cleared
//! environment and check that each resolution layer can name `gemini`:
//! `AMPLIHACK_AGENT_BINARY`, the `agent.binary` setting, and the Gemini CLI's
//! own session markers. The other binaries must still resolve as before.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

struct Fixture {
    dir: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("create tempdir");
        fs::create_dir_all(dir.path().join("home").join(".amplihack")).expect("create home");
        // A `.git` boundary stops the launcher-context walk-up at the work dir.
        fs::create_dir_all(dir.path().join("work").join(".git")).expect("create work dir");
        Self { dir }
    }

    fn home(&self) -> PathBuf {
        self.dir.path().join("home")
    }

    fn work(&self) -> PathBuf {
        self.dir.path().join("work")
    }

    fn write_user_config(&self, body: &str) {
        let path = self.home().join(".amplihack").join("config.toml");
        fs::write(&path, body).expect("write config");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).expect("chmod config");
        }
    }

    fn command(&self, args: &[&str], extra: &[(&str, &str)]) -> Command {
        let mut command = crate::isolated_amplihack::isolated(env!("CARGO_BIN_EXE_amplihack"));
        command
            .env_clear()
            .env(crate::isolated_amplihack::HOME_GUARD_ENV, "1")
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", self.home())
            .env("TMPDIR", std::env::temp_dir())
            .env("AMPLIHACK_NONINTERACTIVE", "1")
            .env("AMPLIHACK_SKIP_AUTO_INSTALL", "1")
            .current_dir(self.work())
            .arg("agent-binary")
            .args(args);
        for (key, value) in extra {
            command.env(key, value);
        }
        command
    }

    /// `amplihack agent-binary` stdout, trimmed. Fails the test on a non-zero exit.
    fn resolve(&self, args: &[&str], extra: &[(&str, &str)]) -> String {
        let output = self
            .command(args, extra)
            .output()
            .expect("run amplihack agent-binary");
        assert!(output.status.success(), "{output:?}");
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }
}

fn work_arg(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

#[test]
fn the_environment_variable_names_gemini() {
    let fx = Fixture::new();
    assert_eq!(
        fx.resolve(&[], &[("AMPLIHACK_AGENT_BINARY", "gemini")]),
        "gemini (env)"
    );
    assert_eq!(
        fx.resolve(&[], &[("AMPLIHACK_AGENT_BINARY", " GEMINI ")]),
        "gemini (env)"
    );
}

#[test]
fn the_agent_binary_setting_names_gemini() {
    let fx = Fixture::new();
    fx.write_user_config("[agent]\nbinary = \"gemini\"\n");
    assert_eq!(fx.resolve(&[], &[]), "gemini (user_config)");
}

/// `GEMINI_CLI=1` is what the Gemini CLI exports to the commands its shell
/// tool runs.
#[test]
fn the_gemini_shell_marker_names_gemini() {
    let fx = Fixture::new();
    assert_eq!(
        fx.resolve(&[], &[("GEMINI_CLI", "1")]),
        "gemini (session_marker)"
    );
}

/// A Gemini hook command gets `GEMINI_PROJECT_DIR` and, for compatibility,
/// `CLAUDE_PROJECT_DIR`. It must resolve to gemini, not claude.
#[test]
fn a_gemini_hook_environment_names_gemini_not_claude() {
    let fx = Fixture::new();
    let dir = work_arg(&fx.work());
    assert_eq!(
        fx.resolve(
            &[],
            &[
                ("GEMINI_PROJECT_DIR", dir.as_str()),
                ("CLAUDE_PROJECT_DIR", dir.as_str()),
            ]
        ),
        "gemini (session_marker)"
    );
}

/// A Claude Code session started inside a Gemini shell still sets
/// `CLAUDECODE`, which answers first.
#[test]
fn claude_inside_a_gemini_shell_is_still_claude() {
    let fx = Fixture::new();
    assert_eq!(
        fx.resolve(&[], &[("GEMINI_CLI", "1"), ("CLAUDECODE", "1")]),
        "claude (session_marker)"
    );
}

/// The `--shell` hand-off carries gemini and clears the Gemini markers on the
/// far side like every other marker.
#[test]
fn the_shell_hand_off_carries_gemini_and_clears_its_markers() {
    let fx = Fixture::new();
    let dir = work_arg(&fx.work());
    let line = fx.resolve(
        &["--shell", "-w", dir.as_str()],
        &[("AMPLIHACK_AGENT_BINARY", "gemini")],
    );
    assert!(line.contains("AMPLIHACK_AGENT_BINARY=gemini "), "{line}");
    assert!(line.contains("-u GEMINI_CLI "), "{line}");
    assert!(line.contains("-u GEMINI_PROJECT_DIR "), "{line}");
}

/// Adding gemini changes nothing for the binaries that were already there.
#[test]
fn every_other_binary_still_resolves_to_itself() {
    let fx = Fixture::new();
    for binary in ["amplifier", "claude", "codex", "copilot"] {
        assert_eq!(
            fx.resolve(&[], &[("AMPLIHACK_AGENT_BINARY", binary)]),
            format!("{binary} (env)")
        );
    }
    assert_eq!(
        fx.resolve(&[], &[("COPILOT_CLI", "1")]),
        "copilot (session_marker)"
    );
    assert_eq!(
        fx.resolve(&[], &[("CLAUDECODE", "1")]),
        "claude (session_marker)"
    );
    assert_eq!(
        fx.resolve(&[], &[("CLAUDE_PROJECT_DIR", "/x")]),
        "claude (session_marker)"
    );
    assert_eq!(fx.resolve(&[], &[]), "copilot (default)");
}

/// A stand-in `gemini`: records its argv, working directory and the agent
/// binary variables, then prints one line. Written by the test; no Python.
#[cfg(unix)]
const FAKE_GEMINI: &str = r#"#!/bin/sh
case "$1" in --version) echo 0.74.0; exit 0 ;; esac
: > "$REC/argv"
for a in "$@"; do printf '%s\n' "$a" >> "$REC/argv"; done
pwd > "$REC/cwd"
printf '%s\n' "$AMPLIHACK_AGENT_BINARY" "$AMPLIHACK_AGENT_BINARY_SOURCE" > "$REC/env"
echo "fake gemini ran"
"#;

/// `amplihack gemini` with the runner's generic argv starts the Gemini CLI
/// found first on PATH, in the step's directory, with Gemini's own flags and
/// no prompt text in argv.
#[cfg(unix)]
#[test]
fn amplihack_gemini_starts_the_gemini_cli_with_its_own_flags() {
    use std::os::unix::fs::PermissionsExt;
    let fx = Fixture::new();
    let bin = fx.dir.path().join("bin");
    let rec = fx.dir.path().join("rec");
    fs::create_dir_all(&bin).unwrap();
    fs::create_dir_all(&rec).unwrap();
    let gemini = bin.join("gemini");
    fs::write(&gemini, FAKE_GEMINI).unwrap();
    fs::set_permissions(&gemini, fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let work = work_arg(&fx.work());

    let mut command = crate::isolated_amplihack::isolated(env!("CARGO_BIN_EXE_amplihack"));
    let output = command
        .env_clear()
        .env(crate::isolated_amplihack::HOME_GUARD_ENV, "1")
        .env("PATH", &path)
        .env("HOME", fx.home())
        .env("TMPDIR", std::env::temp_dir())
        .env("AMPLIHACK_NONINTERACTIVE", "1")
        .env("AMPLIHACK_SKIP_AUTO_INSTALL", "1")
        .env("REC", &rec)
        .current_dir(fx.work())
        .args(["gemini", "--subprocess-safe", "--", "--add-dir", &work])
        .args(["-p", "secret step text 3819"])
        .output()
        .expect("run amplihack gemini");
    assert!(output.status.success(), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stdout).contains("fake gemini ran"));

    let argv: Vec<String> = fs::read_to_string(rec.join("argv"))
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect();
    assert!(
        !argv.iter().any(|a| a.contains("secret step text 3819")),
        "{argv:?}"
    );
    assert!(!argv.iter().any(|a| a == "--add-dir"), "{argv:?}");
    let at = |flag: &str| argv.iter().position(|a| a == flag);
    let mode = at("--approval-mode").expect("approval mode");
    assert_eq!(argv[mode + 1], "yolo");
    let prompt = at("-p").expect("-p");
    let pointer = &argv[prompt + 1];
    let file = pointer
        .split_whitespace()
        .find(|w| w.starts_with('/'))
        .expect("pointer names a file")
        .trim_end_matches('.');
    assert!(file.ends_with("gemini-prompt.md"), "{pointer}");
    let includes: Vec<&String> = argv
        .iter()
        .enumerate()
        .filter(|(i, _)| *i > 0 && argv[*i - 1] == "--include-directories")
        .map(|(_, a)| a)
        .collect();
    assert!(includes.iter().any(|a| **a == work), "{argv:?}");

    let cwd = fs::read_to_string(rec.join("cwd")).unwrap();
    assert_eq!(
        fs::canonicalize(cwd.trim()).unwrap(),
        fs::canonicalize(fx.work()).unwrap()
    );
    let env: Vec<String> = fs::read_to_string(rec.join("env"))
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect();
    assert_eq!(env, ["gemini", "session:gemini"]);
}
