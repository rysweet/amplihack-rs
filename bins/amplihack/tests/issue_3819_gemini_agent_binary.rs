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

/// A stand-in `gemini`: records its argv, working directory, the agent
/// binary variables, the prompt file its `-p` pointer names, the Gemini home
/// it was given and amplihack's hooks in it. With `SAVE` set it saves a
/// setting and a login the way the Gemini CLI does, by a rename. With `HOLD`
/// set it leaves a process behind that keeps its pipes open. Then it
/// prints one line. Written by the test; no Python.
#[cfg(unix)]
const FAKE_GEMINI: &str = r#"#!/bin/sh
case "$1" in --version) echo 0.74.0; exit 0 ;; esac
: > "$REC/argv"
prev=""
for a in "$@"; do
  printf '%s\n' "$a" >> "$REC/argv"
  if [ "$prev" = "-p" ]; then
    f=$(printf '%s' "$a" | sed -e 's/^Read and follow the complete instructions in the file //' -e 's/\. Its contents are the task prompt\.$//')
    [ -f "$f" ] && cp "$f" "$REC/prompt"
  fi
  prev="$a"
done
pwd > "$REC/cwd"
printf '%s\n' "$AMPLIHACK_AGENT_BINARY" "$AMPLIHACK_AGENT_BINARY_SOURCE" > "$REC/env"
printf '%s\n' "$GEMINI_CLI_HOME" > "$REC/gemini-home"
g="${GEMINI_CLI_HOME:-$HOME}/.gemini"
cat "$g/extensions/amplihack-launch-hooks/hooks/hooks.json" > "$REC/hooks.json" 2>/dev/null
cat "$g/settings.json" > "$REC/settings.json" 2>/dev/null
ls "$g/extensions" > "$REC/extensions" 2>/dev/null
if [ -n "$SAVE" ]; then
  mkdir -p "$g"
  echo '{"saved":true}' > "$g/settings.part" && mv -f "$g/settings.part" "$g/settings.json"
  echo 'fake login' > "$g/oauth.part" && mv -f "$g/oauth.part" "$g/oauth_creds.json"
fi
if [ -n "$HOLD" ]; then sleep 20 & fi
if [ -n "$ERR" ]; then cat "$ERR" >&2; exit 1; fi
if [ -n "$OUT" ]; then cat "$OUT"; exit 0; fi
echo "fake gemini ran"
"#;

/// A private HOME with a fake `gemini` first on PATH and a stand-in
/// `amplihack-hooks` where `amplihack install` deploys it.
#[cfg(unix)]
struct GeminiRun {
    fx: Fixture,
    rec: PathBuf,
    path: String,
}

#[cfg(unix)]
impl GeminiRun {
    fn new() -> Self {
        use std::os::unix::fs::PermissionsExt;
        let fx = Fixture::new();
        let bin = fx.dir.path().join("bin");
        let rec = fx.dir.path().join("rec");
        fs::create_dir_all(&bin).unwrap();
        fs::create_dir_all(&rec).unwrap();
        let gemini = bin.join("gemini");
        fs::write(&gemini, FAKE_GEMINI).unwrap();
        fs::set_permissions(&gemini, fs::Permissions::from_mode(0o755)).unwrap();
        let user_bin = fx.home().join(".local").join("bin");
        fs::create_dir_all(&user_bin).unwrap();
        let hooks = user_bin.join("amplihack-hooks");
        fs::write(&hooks, "#!/bin/sh\necho '{}'\n").unwrap();
        fs::set_permissions(&hooks, fs::Permissions::from_mode(0o755)).unwrap();
        let path = format!(
            "{}:{}",
            bin.display(),
            std::env::var("PATH").unwrap_or_default()
        );
        Self { fx, rec, path }
    }

    fn run(&self, args: &[&str], extra: &[(&str, &str)]) -> std::process::Output {
        let mut command = crate::isolated_amplihack::isolated(env!("CARGO_BIN_EXE_amplihack"));
        command
            .env_clear()
            .env(crate::isolated_amplihack::HOME_GUARD_ENV, "1")
            .env("PATH", &self.path)
            .env("HOME", self.fx.home())
            .env("TMPDIR", std::env::temp_dir())
            .env("AMPLIHACK_NONINTERACTIVE", "1")
            .env("AMPLIHACK_SKIP_AUTO_INSTALL", "1")
            .env("REC", &self.rec)
            .current_dir(self.fx.work())
            .arg("gemini")
            .args(args);
        for (key, value) in extra {
            command.env(key, value);
        }
        let output = command.output().expect("run amplihack gemini");
        assert!(output.status.success(), "{output:?}");
        output
    }

    /// Like [`Self::run`], without requiring the launch to succeed.
    fn run_any(&self, args: &[&str], extra: &[(&str, &str)]) -> std::process::Output {
        let mut command = crate::isolated_amplihack::isolated(env!("CARGO_BIN_EXE_amplihack"));
        command
            .env_clear()
            .env(crate::isolated_amplihack::HOME_GUARD_ENV, "1")
            .env("PATH", &self.path)
            .env("HOME", self.fx.home())
            .env("TMPDIR", std::env::temp_dir())
            .env("AMPLIHACK_NONINTERACTIVE", "1")
            .env("AMPLIHACK_SKIP_AUTO_INSTALL", "1")
            .env("REC", &self.rec)
            .current_dir(self.fx.work())
            .arg("gemini")
            .args(args);
        for (key, value) in extra {
            command.env(key, value);
        }
        command.output().expect("run amplihack gemini")
    }

    fn argv(&self) -> Vec<String> {
        self.read("argv").lines().map(str::to_string).collect()
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.rec.join(name)).unwrap_or_default()
    }

    fn hooks(&self) -> serde_json::Value {
        serde_json::from_str(&self.read("hooks.json")).expect("amplihack's hooks were passed")
    }
}

/// The text of every hook command registered for `event` in `hooks`.
#[cfg(unix)]
fn commands(hooks: &serde_json::Value, event: &str) -> Vec<String> {
    hooks["hooks"][event]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|group| group["hooks"].as_array().into_iter().flatten())
        .filter_map(|hook| hook["command"].as_str().map(str::to_string))
        .collect()
}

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

/// The runner's `-p` pointer names a file outside Gemini's workspace, which
/// Gemini will not read. The launcher always gives Gemini a private copy,
/// with amplihack's system-prompt text in front of the task.
#[cfg(unix)]
#[test]
fn the_runner_prompt_reaches_gemini_in_a_private_copy_after_the_contract() {
    let run = GeminiRun::new();
    let outside = run.fx.dir.path().join("runner");
    fs::create_dir_all(&outside).unwrap();
    let runner_file = outside.join("prompt.md");
    fs::write(&runner_file, "the step task 3819").unwrap();
    let pointer = format!(
        "Read and follow the complete instructions in the file {}. Its contents are the task prompt.",
        runner_file.display()
    );
    run.run(&["--subprocess-safe", "--", "-p", &pointer], &[]);

    let argv = run.argv();
    let at = argv.iter().position(|a| a == "-p").expect("-p");
    assert!(
        !argv[at + 1].contains(&*runner_file.to_string_lossy()),
        "{argv:?}"
    );
    let prompt = run.read("prompt");
    let task = prompt
        .find("the step task 3819")
        .expect("the task is in the copy");
    assert!(task > 0, "the contract comes first: {prompt}");
    assert!(prompt[..task].contains("amplihack"), "{prompt}");
    assert_eq!(
        fs::read_to_string(&runner_file).unwrap(),
        "the step task 3819"
    );
}

/// `AMPLIHACK_NO_SYSTEM_PROMPT_APPEND=1` leaves the copy with the task only.
#[cfg(unix)]
#[test]
fn the_system_prompt_opt_out_leaves_only_the_task() {
    let run = GeminiRun::new();
    run.run(
        &["--subprocess-safe", "--", "-p", "only the task 3819"],
        &[("AMPLIHACK_NO_SYSTEM_PROMPT_APPEND", "1")],
    );
    assert_eq!(run.read("prompt"), "only the task 3819");
}

/// A headless step trusts its folder for the session, as a Codex or Claude
/// step does; Gemini otherwise stops at once in a folder it has not trusted.
/// A trust choice in the environment is the caller's and is kept. Folder
/// trust is decided apart from the approval mode, so a caller's own `plan`
/// (or auto-mode's own `yolo`) still gets `--skip-trust`.
#[cfg(unix)]
#[test]
fn a_headless_step_trusts_its_folder_unless_the_caller_chose() {
    let run = GeminiRun::new();
    run.run(&["--subprocess-safe", "--", "-p", "task"], &[]);
    assert!(run.argv().iter().any(|a| a == "--skip-trust"));

    run.run(
        &["--subprocess-safe", "--", "-p", "task"],
        &[("GEMINI_CLI_TRUST_WORKSPACE", "false")],
    );
    assert!(!run.argv().iter().any(|a| a == "--skip-trust"));

    run.run(
        &[
            "--subprocess-safe",
            "--",
            "--approval-mode",
            "plan",
            "-p",
            "task",
        ],
        &[],
    );
    let argv = run.argv();
    assert!(argv.iter().any(|a| a == "--skip-trust"), "{argv:?}");
    assert!(
        argv.windows(2)
            .any(|w| w[0] == "--approval-mode" && w[1] == "plan")
    );
    assert!(!argv.iter().any(|a| a == "yolo"), "{argv:?}");
}

/// amplihack's hooks reach Gemini as an extension in a per-launch home named
/// by `GEMINI_CLI_HOME`, each under its Gemini event and marked with the
/// Gemini protocol. The user's `~/.gemini` gets nothing of amplihack's.
#[cfg(unix)]
#[test]
fn hooks_reach_gemini_in_a_per_launch_home() {
    let run = GeminiRun::new();
    run.run(&["--subprocess-safe", "--", "-p", "task"], &[]);
    let hooks = run.hooks();
    for (event, subcommand) in [
        ("BeforeTool", "pre-tool-use"),
        ("AfterTool", "post-tool-use"),
        ("BeforeAgent", "user-prompt-submit"),
        ("BeforeAgent", "workflow-classification-reminder"),
        ("AfterAgent", "stop"),
        ("SessionStart", "session-start"),
        ("SessionEnd", "session-stop-event"),
        ("PreCompress", "pre-compact"),
    ] {
        let found = commands(&hooks, event);
        assert!(
            found.iter().any(|c| c.ends_with(&format!(" {subcommand}"))
                && c.contains("AMPLIHACK_HOOK_PROTOCOL=gemini")),
            "{event} {subcommand}: {found:?}"
        );
    }
    let events: Vec<&String> = hooks["hooks"].as_object().unwrap().keys().collect();
    for claude_only in [
        "PreToolUse",
        "PostToolUse",
        "UserPromptSubmit",
        "Stop",
        "StopFailure",
    ] {
        assert!(!events.iter().any(|e| *e == claude_only), "{events:?}");
    }
    assert!(!run.fx.home().join(".gemini").exists());
    // The home is gone once the launch ends.
    let home = run.read("gemini-home");
    assert!(home.trim().starts_with('/'), "{home}");
    assert!(!Path::new(home.trim()).exists(), "{home}");
}

/// The user's settings and extensions are in force, and what Gemini saves
/// during the launch, a first login included, ends up in `~/.gemini`.
#[cfg(unix)]
#[test]
fn the_user_settings_are_in_force_and_gemini_saves_are_kept() {
    let run = GeminiRun::new();
    let user = run.fx.home().join(".gemini");
    fs::create_dir_all(user.join("extensions/theirs")).unwrap();
    fs::write(user.join("settings.json"), r#"{"mine":1}"#).unwrap();
    run.run(&["--subprocess-safe", "--", "-p", "task"], &[("SAVE", "1")]);

    assert_eq!(run.read("settings.json"), r#"{"mine":1}"#);
    let extensions = run.read("extensions");
    assert!(extensions.lines().any(|l| l == "theirs"), "{extensions}");
    assert_eq!(
        fs::read_to_string(user.join("settings.json"))
            .unwrap()
            .trim(),
        r#"{"saved":true}"#
    );
    assert_eq!(
        fs::read_to_string(user.join("oauth_creds.json"))
            .unwrap()
            .trim(),
        "fake login"
    );
    let left: Vec<_> = fs::read_dir(user.join("extensions"))
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(left, ["theirs"]);
}

/// A caller's own extension list decides which extensions run. The launch
/// goes on without amplihack's hooks, in the user's own home, and says so.
#[cfg(unix)]
#[test]
fn a_callers_extension_list_is_kept_and_the_missing_hooks_are_named() {
    let run = GeminiRun::new();
    let output = run.run(
        &["--subprocess-safe", "--", "-e", "none", "-p", "task"],
        &[],
    );
    assert_eq!(run.read("gemini-home").trim(), "");
    assert_eq!(run.read("hooks.json"), "");
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("hooks not added"),
        "{output:?}"
    );
}

/// Gemini CLI 0.74.0's JSON result for a headless run, trimmed.
#[cfg(unix)]
const JSON_RESULT: &str = r#"{
  "session_id": "s-1",
  "response": "The step's answer.",
  "stats": {
    "models": {
      "gemini-2.5-pro": {
        "tokens": {"input": 100, "prompt": 140, "candidates": 30, "total": 200, "cached": 40, "thoughts": 25, "tool": 5}
      }
    }
  }
}
"#;

/// A recipe step's tier reaches Gemini as its shipped model and is recorded
/// under the gemini column; the step's answer is Gemini's response alone, and
/// its token counts are appended to the run's usage record.
#[cfg(unix)]
#[test]
fn a_tiered_step_records_its_tier_and_its_usage_and_answers_with_the_response() {
    let run = GeminiRun::new();
    let run_dir = run.fx.dir.path().join("run-dir");
    fs::create_dir_all(&run_dir).unwrap();
    let out = run.fx.dir.path().join("result.json");
    fs::write(&out, JSON_RESULT).unwrap();
    let output = run.run(
        &[
            "--subprocess-safe",
            "--",
            "--model",
            "strong",
            "-p",
            "do the step",
        ],
        &[
            ("OUT", out.to_str().unwrap()),
            ("AMPLIHACK_RUN_DIR", run_dir.to_str().unwrap()),
            ("AMPLIHACK_RUN_ID", "run-3819"),
            ("AMPLIHACK_RECIPE_RUN_ID", "run-3819"),
        ],
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert_eq!(stdout.trim_end(), "The step's answer.", "{output:?}");

    let argv = run.argv();
    let at = |flag: &str| argv.iter().position(|a| a == flag);
    assert_eq!(
        argv[at("--output-format").expect("json asked for") + 1],
        "json"
    );
    let model = &argv[at("--model").expect("a model") + 1];
    assert!(model.starts_with("gemini-"), "{argv:?}");

    let tiers = fs::read_to_string(run_dir.join("model-tiers.jsonl")).expect("tier record");
    let tier: serde_json::Value = serde_json::from_str(tiers.lines().last().unwrap()).unwrap();
    assert_eq!(tier["column"], "gemini");
    assert_eq!(tier["tier"], "strong");
    assert_eq!(tier["effective_model"], model.as_str());

    let usage = fs::read_to_string(run_dir.join("agent-usage.jsonl")).expect("usage record");
    let lines: Vec<&str> = usage.lines().collect();
    assert_eq!(lines.len(), 1, "{usage}");
    let line: serde_json::Value = serde_json::from_str(lines[0]).unwrap();
    assert_eq!(line["harness"], "gemini");
    assert_eq!(line["run_id"], "run-3819");
    assert_eq!(line["input_tokens"], 100);
    assert_eq!(line["output_tokens"], 30);
    assert_eq!(line["cached_tokens"], 40);
    assert_eq!(line["thoughts_tokens"], 25);
    assert_eq!(line["tool_tokens"], 5);
    assert_eq!(line["total_tokens"], 200);
    assert!(line.get("cost_usd").is_none(), "{line}");
    assert!(
        !usage.contains("do the step"),
        "no prompt text in the record"
    );
}

/// A headless step that records no usage succeeds and says why on stderr:
/// the record's lock is held, the output is not JSON, or the caller chose
/// the output format.
#[cfg(unix)]
#[test]
fn a_step_that_records_no_usage_says_why() {
    let run = GeminiRun::new();
    let run_dir = run.fx.dir.path().join("run-dir");
    fs::create_dir_all(&run_dir).unwrap();
    let out = run.fx.dir.path().join("result.json");
    fs::write(&out, JSON_RESULT).unwrap();
    let out = out.to_str().unwrap();
    let dir = ("AMPLIHACK_RUN_DIR", run_dir.to_str().unwrap());
    let plain = ["--subprocess-safe", "--", "-p", "do the step"];
    let chosen = ["--subprocess-safe", "--", "-o", "json", "-p", "do the step"];

    let record = fs::File::create(run_dir.join("agent-usage.jsonl")).unwrap();
    record.lock().unwrap();
    let locked = run.run(&plain, &[("OUT", out), dir]);
    record.unlock().unwrap();
    assert_eq!(
        String::from_utf8_lossy(&locked.stdout).trim_end(),
        "The step's answer."
    );
    let not_json = run.run(&plain, &[dir]);
    let caller = run.run(&chosen, &[("OUT", out), dir]);
    for (output, reason) in [
        (&locked, "another writer held the file's lock"),
        (&not_json, "Gemini's stdout was not its JSON result"),
        (&caller, "the caller chose Gemini's output format"),
    ] {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let warnings: Vec<&str> = stderr
            .lines()
            .filter(|l| l.contains("no usage line written to agent-usage.jsonl"))
            .collect();
        assert_eq!(warnings.len(), 1, "{reason}: {stderr}");
        assert!(warnings[0].contains(reason), "{stderr}");
    }
    let usage = fs::read_to_string(run_dir.join("agent-usage.jsonl")).unwrap();
    assert!(usage.is_empty(), "{usage}");
}

/// A process Gemini leaves behind with its pipes open does not hold up the
/// step, and neither the answer nor the usage is lost.
#[cfg(unix)]
#[test]
fn a_process_gemini_leaves_behind_does_not_hang_the_step() {
    let run = GeminiRun::new();
    let run_dir = run.fx.dir.path().join("run-dir");
    fs::create_dir_all(&run_dir).unwrap();
    let out = run.fx.dir.path().join("result.json");
    fs::write(&out, JSON_RESULT).unwrap();
    let started = std::time::Instant::now();
    let output = run.run(
        &["--subprocess-safe", "--", "-p", "do the step"],
        &[
            ("OUT", out.to_str().unwrap()),
            ("HOLD", "1"),
            ("AMPLIHACK_RUN_DIR", run_dir.to_str().unwrap()),
        ],
    );
    assert!(started.elapsed().as_secs() < 18, "{:?}", started.elapsed());
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim_end(),
        "The step's answer."
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("still open 5s after Gemini exited"),
        "{stderr}"
    );
    let usage = fs::read_to_string(run_dir.join("agent-usage.jsonl")).expect("usage record");
    assert_eq!(usage.lines().count(), 1, "{usage}");
}

/// A quota stop as Gemini CLI 0.74.0 writes it to stderr under `-o json`:
/// bare pretty-printed JSON, built from its released source (see that
/// fixture directory's `gemini-json-output-0.74.0.ts.txt`).
const GEMINI_QUOTA_STOP: &str = include_str!(
    "../../../crates/amplihack-cli/src/commands/launch/fixtures/gemini-quota-stop-0.74.0.stderr"
);

/// A Gemini quota stop exits non-zero, and amplihack adds a line the limit
/// readers recognise, carrying the reset Gemini stated.
#[cfg(unix)]
#[test]
fn a_quota_stop_exits_non_zero_with_a_limit_line() {
    let run = GeminiRun::new();
    let err = run.fx.dir.path().join("error.txt");
    fs::write(&err, GEMINI_QUOTA_STOP).unwrap();
    let output = run.run_any(
        &["--subprocess-safe", "--", "-p", "do the step"],
        &[("ERR", err.to_str().unwrap())],
    );
    assert!(!output.status.success(), "{output:?}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("\"type\": \"TerminalQuotaError\""),
        "Gemini's own report is passed on: {stderr}"
    );
    assert!(
        stderr
            .lines()
            .any(|l| l.to_ascii_lowercase().contains("usage limit")
                && l.contains("Suggested retry after 3600s.")
                && l.contains(" resets ")),
        "{stderr}"
    );
}

/// An ordinary Gemini error is not reported as a limit.
#[cfg(unix)]
#[test]
fn an_ordinary_error_adds_no_limit_line() {
    let run = GeminiRun::new();
    let err = run.fx.dir.path().join("error.txt");
    fs::write(
        &err,
        "{\n  \"error\": {\n    \"type\": \"FatalAuthenticationError\",\n    \
         \"message\": \"Please set an Auth method.\",\n    \"code\": 41\n  }\n}\n",
    )
    .unwrap();
    let output = run.run_any(
        &["--subprocess-safe", "--", "-p", "do the step"],
        &[("ERR", err.to_str().unwrap())],
    );
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr).to_ascii_lowercase();
    assert!(!stderr.contains("usage limit"), "{stderr}");
}
