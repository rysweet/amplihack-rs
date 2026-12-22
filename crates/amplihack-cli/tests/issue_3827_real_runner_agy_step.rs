//! Issue #3827: a recipe agent step reaches agy, Google's Antigravity CLI,
//! through the runner built at the revision in
//! `claude-plugin/recipe-runner.rev`, with `AMPLIHACK_AGENT_BINARY=agy` as the
//! only selection. Auto-drive starts its agent turns through the same
//! variable and the same runner.
//!
//! ```text
//! amplihack recipe run <recipes>/issue-3827-step.yaml
//!   recipe-runner-rs
//!     step-08-implement     an agent step, model: "strong"
//!       amplihack agy       the wrapper the runner starts
//!         agy               a fake agy written by this test
//! ```
//!
//! What it asserts: the fake ran headless (`-p`) in the step's folder with
//! agy's permission flag; the prompt file the pointer names holds the step's
//! task, which is never in argv; the workspace hooks file was there before
//! agy started; the step's output is agy's reply; the run's guidance log
//! records the step as having a hook; and its tier record names the `agy`
//! column.
//!
//! There is no skip path and no `#[ignore]`. The real agy is never started.

#![cfg(unix)]

use crate::isolated_amplihack::HOME_GUARD_ENV;
use crate::issue_3819_real_runner_gemini_step::{describe, private_dir, recorded, repo_root};
use crate::support::amplihack_bin::amplihack_bin;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Stdio;

/// A token the step's prompt carries, so the prompt file can be matched to
/// this test and to nothing else.
const TASK_TOKEN: &str = "QZV3827STEPTASK";

const RECIPE: &str = r#"name: "issue-3827-step"
description: "one agent step, run on agy"
version: "1.0.0"
context: {}
steps:
  - id: "step-08-implement"
    type: "agent"
    model: "strong"
    prompt: |
      QZV3827STEPTASK: reply with the single word done and stop. Change nothing.
    output: "answer"
  - id: "show-answer"
    type: "bash"
    command: |
      printf 'answer=[%s]\n' {{answer}} > "$AMPLIHACK_3827_REC/answer"
"#;

/// A fake agy. It answers the version probe, records its argv one per line,
/// its working directory, the file its `-p` pointer names, the workspace
/// hooks file and the run directory, and prints a plain-text reply.
const FAKE_AGY: &str = r#"#!/bin/sh
case "$1" in --version) echo 1.6.1; exit 0 ;; esac
rec="$AMPLIHACK_3827_REC"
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
[ -f .agents/hooks.json ] && cp .agents/hooks.json "$rec/hooks.$n"
printf '%s\n' "$AMPLIHACK_RUN_DIR" > "$rec/run-dir.$n"
echo done
"#;

#[test]
fn a_recipe_agent_step_runs_on_agy_through_the_pinned_runner() {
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
    let user_bin = home.join(".local/bin");
    for dir in [
        &home,
        &amplihack_home,
        &tools,
        &rec,
        &work_root,
        &recipes,
        &user_bin,
        &home.join("profiles"),
    ] {
        private_dir(dir);
    }
    let recipe = recipes.join("issue-3827-step.yaml");
    fs::write(&recipe, RECIPE).unwrap();
    let project = root.join("project");
    crate::support::git_fixture::init_with_commit(&project);
    fs::set_permissions(&project, fs::Permissions::from_mode(0o700)).unwrap();
    crate::support::exec_stub::write_executable(&tools.join("agy"), FAKE_AGY, 0o700);
    crate::support::exec_stub::write_executable(
        &user_bin.join("amplihack-hooks"),
        "#!/bin/sh\necho '{}'\n",
        0o700,
    );

    let path = format!("{}:/usr/local/bin:/usr/bin:/bin", tools.display());
    let output = crate::isolated_amplihack::isolated(amplihack_bin())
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
        .env("AMPLIHACK_AGENT_BINARY", "agy")
        .env("AMPLIHACK_LAUNCHER_BINARY", amplihack_bin())
        .env("AMPLIHACK_3827_REC", &rec)
        .env("AMPLIHACK_NONINTERACTIVE", "1")
        .env("AMPLIHACK_NO_FRESHNESS_CHECK", "1")
        .env("AMPLIHACK_SKIP_AUTO_INSTALL", "1")
        .env("AMPLIHACK_SKIP_POWER_STEERING", "1")
        .env("AMPLIHACK_SKIP_REFLECTION", "1")
        .env("AMPLIHACK_CLEANUP_ON_EXIT", "0")
        .env("AMPLIHACK_GOVERNOR", "off")
        .env("AMPLIHACK_USAGE_LIMIT_WAIT", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("run recipe");
    let shown = describe(&output, &rec);
    assert!(output.status.success(), "the run must succeed:\n{shown}");

    let launches = recorded(&rec, "argv.");
    assert_eq!(
        launches.len(),
        1,
        "the step must have launched agy once:\n{shown}"
    );
    let argv: Vec<&str> = launches[0].lines().collect();
    assert!(argv.contains(&"-p"), "headless launch: {argv:?}\n{shown}");
    assert!(
        argv.contains(&"--dangerously-skip-permissions"),
        "{argv:?}\n{shown}"
    );
    assert!(
        !argv.contains(&"strong"),
        "no tier word reaches agy: {argv:?}"
    );
    assert!(
        !argv.iter().any(|a| a.contains(TASK_TOKEN)),
        "the task is never on argv: {argv:?}"
    );
    assert!(
        recorded(&rec, "prompt.")
            .iter()
            .any(|p| p.contains(TASK_TOKEN)),
        "the pointer file holds the step's task:\n{shown}"
    );
    let hooks = recorded(&rec, "hooks.").concat();
    assert!(
        hooks.contains("AMPLIHACK_HOOK_PROTOCOL=agy"),
        "agy finds amplihack's hooks in the step's folder:\n{shown}"
    );
    let cwd = recorded(&rec, "cwd.").concat();
    let cwd = PathBuf::from(cwd.trim());
    assert_eq!(
        cwd.canonicalize().unwrap(),
        project.canonicalize().unwrap(),
        "agy starts in the step's folder:\n{shown}"
    );
    assert_eq!(
        recorded(&rec, "answer").concat().trim_end(),
        "answer=[done]",
        "the step's output is agy's reply:\n{shown}"
    );

    let run_dirs = recorded(&rec, "run-dir.");
    let run_dir = PathBuf::from(run_dirs[0].trim());
    let log = fs::read_to_string(run_dir.join("guidance.log")).expect("guidance log");
    let starts: Vec<serde_json::Value> = log
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .filter(|r: &serde_json::Value| {
            r["event"]
                .as_str()
                .is_some_and(|e| e.starts_with("guidance_step_"))
        })
        .collect();
    assert_eq!(starts.len(), 1, "{log}");
    assert_eq!(starts[0]["event"], "guidance_step_hooked", "{log}");
    assert_eq!(starts[0]["tool"], "agy", "{log}");
    let tiers = fs::read_to_string(run_dir.join("model-tiers.jsonl")).expect("tier record");
    let tier: serde_json::Value = serde_json::from_str(tiers.lines().last().unwrap()).unwrap();
    assert_eq!(tier["column"], "agy", "{tiers}");
    assert_eq!(tier["tier"], "strong", "{tiers}");
}
