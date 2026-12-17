//! Issue #3819, point 2: a recipe agent step reaches the Gemini CLI through
//! the runner built at the revision in `claude-plugin/recipe-runner.rev`,
//! with `AMPLIHACK_AGENT_BINARY=gemini` as the only selection. Auto-drive
//! starts its agent turns through the same variable and the same runner, so
//! this is also the path an auto-drive turn takes.
//!
//! ```text
//! amplihack recipe run <recipes>/issue-3819-step.yaml
//!   recipe-runner-rs
//!     step-08-implement     an agent step, model: "strong"
//!       amplihack gemini    the wrapper the runner starts
//!         gemini            a fake Gemini CLI written by this test
//! ```
//!
//! What it asserts: the fake ran headless (`-p`) in the step's folder with
//! Gemini's own flags (`--include-directories`, `--approval-mode yolo`,
//! `--output-format json`), on the shipped `gemini` tier model; the prompt
//! file the pointer names holds the step's task; the step's output is the
//! JSON `response` alone; and the run directory holds a `gemini` tier record
//! and one usage line with the fake's token counts and no cost.
//!
//! There is no skip path and no `#[ignore]`.

#![cfg(unix)]

use crate::isolated_amplihack::HOME_GUARD_ENV;
use crate::support::amplihack_bin::amplihack_bin;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;

/// A token the step's prompt carries, so the prompt file can be matched to
/// this test and to nothing else.
const TASK_TOKEN: &str = "QZV3819STEPTASK";

const RECIPE: &str = r#"name: "issue-3819-step"
description: "one agent step, run on gemini"
version: "1.0.0"
context: {}
steps:
  - id: "step-08-implement"
    type: "agent"
    model: "strong"
    prompt: |
      QZV3819STEPTASK: reply with the single word done and stop. Change nothing.
    output: "answer"
  - id: "show-answer"
    type: "bash"
    command: |
      printf 'answer=[%s]\n' {{answer}} > "$AMPLIHACK_3819_REC/answer"
"#;

/// A fake Gemini CLI. It answers the version probe, records its argv one per
/// line, its working directory, the file its `-p` pointer names and the run
/// directory it was given, drains stdin, and prints a canned JSON result.
const FAKE_GEMINI: &str = r#"#!/bin/sh
case "$1" in --version) echo 0.74.0; exit 0 ;; esac
rec="$AMPLIHACK_3819_REC"
n=$$
: > "$rec/argv.$n"
prev=""
for a in "$@"; do
  printf '%s\n' "$a" >> "$rec/argv.$n"
  if [ "$prev" = "-p" ]; then
    f=$(printf '%s' "$a" | sed -e 's/^Read and follow the complete instructions in the file //' -e 's/\. Its contents are the task prompt\.$//')
    [ -f "$f" ] && cp "$f" "$rec/prompt.$n"
  fi
  prev="$a"
done
pwd > "$rec/cwd.$n"
printf '%s\n' "$AMPLIHACK_RUN_DIR" > "$rec/run-dir.$n"
cat > /dev/null
cat <<'JSON'
{"session_id":"s-3819","response":"done","stats":{"models":{"gemini-2.5-pro":{"tokens":{"input":120,"prompt":150,"candidates":12,"total":180,"cached":30,"thoughts":40,"tool":8}}}}}
JSON
exit 0
"#;

pub(crate) fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("the repo root is two levels above the crate manifest")
        .to_path_buf()
}

pub(crate) fn private_dir(path: &Path) {
    fs::create_dir_all(path).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
}

/// The files in `rec` whose names start with `prefix`, read as text.
pub(crate) fn recorded(rec: &Path, prefix: &str) -> Vec<String> {
    let mut files: Vec<PathBuf> = fs::read_dir(rec)
        .map(|entries| {
            entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.starts_with(prefix))
                })
                .collect()
        })
        .unwrap_or_default();
    files.sort();
    files
        .iter()
        .map(|p| fs::read_to_string(p).unwrap_or_default())
        .collect()
}

pub(crate) fn describe(output: &std::process::Output, rec: &Path) -> String {
    let mut text = String::new();
    if let Ok(entries) = fs::read_dir(rec) {
        for entry in entries.flatten() {
            text.push_str(&format!(
                "--- {} ---\n{}\n",
                entry.file_name().to_string_lossy(),
                fs::read_to_string(entry.path()).unwrap_or_default()
            ));
        }
    }
    format!(
        "exit {:?}\n--- stdout ---\n{}\n--- stderr ---\n{}\n{}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
        text
    )
}

/// Run [`RECIPE`] on `gemini`, with `fake_gemini` as the Gemini CLI and
/// `extra_env` set for the run, and return the temporary root (kept alive
/// for the caller), the record directory and the run's output.
pub(crate) fn run_recipe_on_gemini(
    fake_gemini: &str,
    extra_env: &[(&str, &str)],
) -> (tempfile::TempDir, PathBuf, std::process::Output) {
    run_recipe_on_gemini_with_stdin(fake_gemini, extra_env, Stdio::null())
}

/// [`run_recipe_on_gemini`], with `stdin` as the stdin of
/// `amplihack recipe run`, which the runner hands on to a `gemini` step.
pub(crate) fn run_recipe_on_gemini_with_stdin(
    fake_gemini: &str,
    extra_env: &[(&str, &str)],
    stdin: Stdio,
) -> (tempfile::TempDir, PathBuf, std::process::Output) {
    let runner = crate::pinned_runner::pinned_runner(&repo_root());
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
    let home = root.join("home");
    let amplihack_home = home.join(".amplihack");
    let tools = root.join("tools");
    let rec = root.join("rec");
    let work_root = root.join("work");
    let recipes = root.join("recipes");
    for dir in [
        &home,
        &amplihack_home,
        &tools,
        &rec,
        &work_root,
        &recipes,
        &home.join("profiles"),
    ] {
        private_dir(dir);
    }
    let recipe = recipes.join("issue-3819-step.yaml");
    fs::write(&recipe, RECIPE).unwrap();
    let project = root.join("project");
    crate::support::git_fixture::init_with_commit(&project);
    fs::set_permissions(&project, fs::Permissions::from_mode(0o700)).unwrap();
    crate::support::exec_stub::write_executable(&tools.join("gemini"), fake_gemini, 0o700);

    let path = format!("{}:/usr/local/bin:/usr/bin:/bin", tools.display());
    let mut command = crate::isolated_amplihack::isolated(amplihack_bin());
    command
        .args(["recipe", "run"])
        .arg(&recipe)
        .arg("-w")
        .arg(&project)
        .arg("--no-detach")
        .current_dir(&project)
        .env(HOME_GUARD_ENV, "1")
        .env("PATH", &path)
        .env("HOME", &home)
        .env("AMPLIHACK_HOME", &amplihack_home)
        .env("AMPLIHACK_CLAUDE_PROFILE_ROOT", home.join("profiles"))
        .env("AMPLIHACK_WORK_ROOT", &work_root)
        .env("RECIPE_RUNNER_RS_PATH", &runner)
        .env("AMPLIHACK_AGENT_BINARY", "gemini")
        .env("AMPLIHACK_LAUNCHER_BINARY", amplihack_bin())
        .env("AMPLIHACK_3819_REC", &rec)
        .env("AMPLIHACK_NONINTERACTIVE", "1")
        .env("AMPLIHACK_NO_FRESHNESS_CHECK", "1")
        .env("AMPLIHACK_SKIP_AUTO_INSTALL", "1")
        .env("AMPLIHACK_SKIP_POWER_STEERING", "1")
        .env("AMPLIHACK_SKIP_REFLECTION", "1")
        .env("AMPLIHACK_CLEANUP_ON_EXIT", "0")
        .env("AMPLIHACK_GOVERNOR", "off")
        .env("AMPLIHACK_USAGE_LIMIT_WAIT", "0")
        .stdin(stdin)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (key, value) in extra_env {
        command.env(key, value);
    }
    let output = command.output().expect("run recipe");
    (tmp, rec, output)
}

#[test]
fn a_recipe_agent_step_runs_on_gemini_through_the_pinned_runner() {
    let (_tmp, rec, output) = run_recipe_on_gemini(FAKE_GEMINI, &[]);
    let shown = describe(&output, &rec);
    assert!(output.status.success(), "the run must succeed:\n{shown}");

    let launches = recorded(&rec, "argv.");
    assert_eq!(
        launches.len(),
        1,
        "the agent step must have launched gemini once:\n{shown}"
    );
    let argv: Vec<&str> = launches[0].lines().collect();
    let value = |flag: &str| {
        argv.iter()
            .position(|a| *a == flag)
            .and_then(|i| argv.get(i + 1).copied())
    };
    assert!(value("-p").is_some(), "headless launch: {argv:?}\n{shown}");
    assert_eq!(value("--approval-mode"), Some("yolo"), "{argv:?}");
    assert_eq!(value("--output-format"), Some("json"), "{argv:?}");
    assert!(
        !argv.contains(&"--add-dir"),
        "the runner's --add-dir is Gemini's --include-directories: {argv:?}"
    );
    let model = value("--model").expect("the tier reaches gemini as a model");
    assert!(model.starts_with("gemini-"), "{argv:?}");
    assert!(
        !argv.contains(&"strong"),
        "no tier word reaches gemini: {argv:?}"
    );

    let prompts = recorded(&rec, "prompt.");
    assert!(
        prompts.iter().any(|p| p.contains(TASK_TOKEN)),
        "the pointer file holds the step's task:\n{shown}"
    );
    assert!(
        !argv.iter().any(|a| a.contains(TASK_TOKEN)),
        "the task is never on argv: {argv:?}"
    );

    assert_eq!(
        recorded(&rec, "answer").concat().trim_end(),
        "answer=[done]",
        "the step's output is the JSON response alone:\n{shown}"
    );

    let run_dirs = recorded(&rec, "run-dir.");
    let run_dir = PathBuf::from(run_dirs[0].trim());
    assert!(
        run_dir.is_dir(),
        "the step ran with a run directory:\n{shown}"
    );
    let tiers = fs::read_to_string(run_dir.join("model-tiers.jsonl")).expect("tier record");
    let tier: serde_json::Value = serde_json::from_str(tiers.lines().last().unwrap()).unwrap();
    assert_eq!(tier["column"], "gemini", "{tiers}");
    assert_eq!(tier["tier"], "strong", "{tiers}");
    let usage = fs::read_to_string(run_dir.join("agent-usage.jsonl")).expect("usage record");
    let lines: Vec<&str> = usage.lines().collect();
    assert_eq!(lines.len(), 1, "{usage}");
    let line: serde_json::Value = serde_json::from_str(lines[0]).unwrap();
    assert_eq!(line["harness"], "gemini", "{line}");
    assert_eq!(line["input_tokens"], 120, "{line}");
    assert_eq!(line["output_tokens"], 12, "{line}");
    assert_eq!(line["total_tokens"], 180, "{line}");
    assert!(line.get("cost_usd").is_none(), "{line}");
    assert!(!usage.contains(TASK_TOKEN), "no prompt text in the record");
}
