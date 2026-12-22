//! Issue #3827: `agy`, Google's Antigravity CLI, is a launch target on a par
//! with `gemini`.
//!
//! Every test runs the real `amplihack` with a private HOME and a fake `agy`
//! first on PATH. No test starts the real agy.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

/// A stand-in `agy`: records its argv, working directory, the agent binary
/// variables and the prompt file its `-p` pointer names, then prints one
/// line. With `OUT` set it prints that file instead; with `ERR` set it
/// prints that file to stderr and exits `EXIT`, else 1. Written by the test;
/// no Python.
#[cfg(unix)]
const FAKE_AGY: &str = r#"#!/bin/sh
case "$1" in --version) echo 1.6.1; exit 0 ;; esac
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
[ -f .agents/hooks.json ] && cp .agents/hooks.json "$REC/hooks.json"
prev=""
for a in "$@"; do
  if [ "$prev" = "--add-dir" ] && [ -f "$a/.agents/hooks.json" ]; then
    printf '%s\n' "$a" >> "$REC/hooks-folder"
    cp "$a/.agents/hooks.json" "$REC/added-hooks.json"
  fi
  prev="$a"
done
printf '%s\n' "$AMPLIHACK_AGENT_BINARY" "$AMPLIHACK_AGENT_BINARY_SOURCE" > "$REC/env"
if [ -n "$ERR" ]; then cat "$ERR" >&2; exit "${EXIT:-1}"; fi
if [ -n "$OUT" ]; then cat "$OUT"; exit 0; fi
echo "fake agy ran"
"#;

/// A private HOME with a fake `agy` first on PATH and a stand-in
/// `amplihack-hooks` where `amplihack install` deploys it.
#[cfg(unix)]
struct AgyRun {
    dir: tempfile::TempDir,
    rec: PathBuf,
    path: String,
}

#[cfg(unix)]
impl AgyRun {
    fn new() -> Self {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("create tempdir");
        let home = dir.path().join("home");
        fs::create_dir_all(home.join(".amplihack")).unwrap();
        // A `.git` boundary stops the launcher-context walk-up at the work dir.
        fs::create_dir_all(dir.path().join("work").join(".git")).unwrap();
        let bin = dir.path().join("bin");
        let rec = dir.path().join("rec");
        fs::create_dir_all(&bin).unwrap();
        fs::create_dir_all(&rec).unwrap();
        let agy = bin.join("agy");
        fs::write(&agy, FAKE_AGY).unwrap();
        fs::set_permissions(&agy, fs::Permissions::from_mode(0o755)).unwrap();
        let user_bin = home.join(".local").join("bin");
        fs::create_dir_all(&user_bin).unwrap();
        let hooks = user_bin.join("amplihack-hooks");
        fs::write(&hooks, "#!/bin/sh\necho '{}'\n").unwrap();
        fs::set_permissions(&hooks, fs::Permissions::from_mode(0o755)).unwrap();
        let path = format!(
            "{}:{}",
            bin.display(),
            std::env::var("PATH").unwrap_or_default()
        );
        Self { dir, rec, path }
    }

    fn home(&self) -> PathBuf {
        self.dir.path().join("home")
    }

    fn work(&self) -> PathBuf {
        self.dir.path().join("work")
    }

    fn command(&self, args: &[&str], extra: &[(&str, &str)]) -> Command {
        let mut command = crate::isolated_amplihack::isolated(env!("CARGO_BIN_EXE_amplihack"));
        command
            .env_clear()
            .env(crate::isolated_amplihack::HOME_GUARD_ENV, "1")
            .env("PATH", &self.path)
            .env("HOME", self.home())
            .env("TMPDIR", std::env::temp_dir())
            .env("AMPLIHACK_NONINTERACTIVE", "1")
            .env("AMPLIHACK_SKIP_AUTO_INSTALL", "1")
            .env("REC", &self.rec)
            .current_dir(self.work())
            .arg("agy")
            .args(args);
        for (key, value) in extra {
            command.env(key, value);
        }
        command
    }

    fn run(&self, args: &[&str], extra: &[(&str, &str)]) -> Output {
        let output = self
            .command(args, extra)
            .output()
            .expect("run amplihack agy");
        assert!(output.status.success(), "{output:?}");
        output
    }

    fn argv(&self) -> Vec<String> {
        self.read("argv").lines().map(str::to_string).collect()
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.rec.join(name)).unwrap_or_default()
    }
}

/// `amplihack agy` with the runner's generic argv starts the agy found first
/// on PATH, in the step's directory, as `agy -p <pointer>`, with no prompt
/// text in argv, its `--add-dir` kept, the documented permission flag added,
/// and its reply passed on when stdout is a pipe.
#[cfg(unix)]
#[test]
fn amplihack_agy_starts_agy_headless_with_a_pointer_and_the_permission_flag() {
    let run = AgyRun::new();
    let work = run.work().to_string_lossy().into_owned();
    let output = run.run(
        &[
            "--subprocess-safe",
            "--",
            "--add-dir",
            &work,
            "-p",
            "secret step text 3827",
        ],
        &[],
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("fake agy ran"));

    let argv = run.argv();
    assert!(
        !argv.iter().any(|a| a.contains("secret step text 3827")),
        "{argv:?}"
    );
    let at = |flag: &str| argv.iter().position(|a| a == flag);
    let added: Vec<&String> = argv
        .iter()
        .enumerate()
        .filter(|(i, _)| *i > 0 && argv[*i - 1] == "--add-dir")
        .map(|(_, a)| a)
        .collect();
    assert!(
        added.iter().any(|a| **a == work),
        "--add-dir is kept: {argv:?}"
    );
    assert!(at("--dangerously-skip-permissions").is_some(), "{argv:?}");
    let prompt = at("-p").expect("-p");
    let pointer = &argv[prompt + 1];
    let file = pointer
        .split_whitespace()
        .find(|w| w.starts_with('/'))
        .expect("pointer names a file")
        .trim_end_matches('.');
    assert!(file.ends_with("agy-prompt.md"), "{pointer}");
    assert!(run.read("prompt").contains("secret step text 3827"));

    let cwd = run.read("cwd");
    assert_eq!(
        fs::canonicalize(cwd.trim()).unwrap(),
        fs::canonicalize(run.work()).unwrap()
    );
    let env: Vec<String> = run.read("env").lines().map(str::to_string).collect();
    assert_eq!(env, ["agy", "session:agy"]);
}

/// The runner's `-p` pointer names a file the step wrote. agy is given a
/// private copy, with amplihack's system-prompt text in front of the task,
/// and the runner's own file is left as it was.
#[cfg(unix)]
#[test]
fn the_runner_prompt_reaches_agy_in_a_private_copy_after_the_contract() {
    let run = AgyRun::new();
    let outside = run.dir.path().join("runner");
    fs::create_dir_all(&outside).unwrap();
    let runner_file = outside.join("prompt.md");
    fs::write(&runner_file, "the step task 3827").unwrap();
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
        .find("the step task 3827")
        .expect("the task is in the copy");
    assert!(task > 0, "the contract comes first: {prompt}");
    assert!(prompt[..task].contains("amplihack"), "{prompt}");
    assert_eq!(
        fs::read_to_string(&runner_file).unwrap(),
        "the step task 3827"
    );
}

/// `AMPLIHACK_NO_SYSTEM_PROMPT_APPEND=1` leaves the copy with the task only.
#[cfg(unix)]
#[test]
fn the_system_prompt_opt_out_leaves_only_the_task() {
    let run = AgyRun::new();
    run.run(
        &["--subprocess-safe", "--", "-p", "only the task 3827"],
        &[("AMPLIHACK_NO_SYSTEM_PROMPT_APPEND", "1")],
    );
    assert_eq!(run.read("prompt"), "only the task 3827");
}

/// A caller who chose agy's permission flag or an execution mode keeps that
/// choice, and nothing is added beside it.
#[cfg(unix)]
#[test]
fn a_callers_own_permission_choice_is_kept() {
    let run = AgyRun::new();
    run.run(
        &["--subprocess-safe", "--", "--mode", "plan", "-p", "task"],
        &[],
    );
    let argv = run.argv();
    assert!(
        !argv.iter().any(|a| a == "--dangerously-skip-permissions"),
        "{argv:?}"
    );
    assert!(argv.iter().any(|a| a == "plan"), "{argv:?}");

    run.run(
        &[
            "--subprocess-safe",
            "--",
            "--dangerously-skip-permissions",
            "-p",
            "task",
        ],
        &[],
    );
    let argv = run.argv();
    assert_eq!(
        argv.iter()
            .filter(|a| *a == "--dangerously-skip-permissions")
            .count(),
        1,
        "{argv:?}"
    );
}

/// An interactive `amplihack agy` with no prompt passes its arguments on
/// unchanged and adds no permission flag.
#[cfg(unix)]
#[test]
fn an_interactive_launch_passes_its_arguments_unchanged() {
    let run = AgyRun::new();
    run.run(&["--subprocess-safe", "--", "--model", "m-3827"], &[]);
    assert_eq!(run.argv(), ["--model", "m-3827"]);
}

/// agy's exit code reaches the caller, and its stderr is not swallowed.
#[cfg(unix)]
#[test]
fn a_failed_agy_run_exits_non_zero() {
    let run = AgyRun::new();
    let err = run.dir.path().join("err.txt");
    fs::write(&err, "an ordinary agy error 3827\n").unwrap();
    let output = run
        .command(
            &["--subprocess-safe", "--", "-p", "task"],
            &[("ERR", err.to_str().unwrap())],
        )
        .output()
        .expect("run amplihack agy");
    assert!(!output.status.success(), "{output:?}");
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("an ordinary agy error 3827"),
        "{output:?}"
    );
    assert!(limit_lines(&output).is_empty(), "{output:?}");
}

/// The lines `amplihack agy` printed on stderr for a usage-limit stop.
#[cfg(unix)]
fn limit_lines(output: &Output) -> Vec<String> {
    String::from_utf8_lossy(&output.stderr)
        .lines()
        .filter(|l| l.starts_with("agy usage limit ("))
        .map(str::to_string)
        .collect()
}

/// Run a headless launch whose fake agy prints `report` after `AGY_ERROR: `
/// on stderr and exits 3, as agy 1.6.1 does when a turn ends on a model
/// error.
#[cfg(unix)]
fn stopped_on(run: &AgyRun, report: &str) -> Output {
    let err = run.dir.path().join("err.txt");
    fs::write(&err, format!("some progress\nAGY_ERROR: {report}\n")).unwrap();
    run.command(
        &["--subprocess-safe", "--", "-p", "task"],
        &[("ERR", err.to_str().unwrap()), ("EXIT", "3")],
    )
    .output()
    .expect("run amplihack agy")
}

/// Issue #3827: a quota stop in agy's `AGY_ERROR` report becomes one
/// usage-limit line naming its kind and its reset, after agy's own stderr,
/// which is passed on, and agy's exit code reaches the caller.
#[cfg(unix)]
#[test]
fn a_quota_stop_prints_one_usage_limit_line_with_its_kind_and_reset() {
    let run = AgyRun::new();
    let output = stopped_on(
        &run,
        r#"{"status":"RESOURCE_EXHAUSTED","code":429,"retryable":false,"short_error":"Usage limit reached","retry_after_seconds":3600}"#,
    );
    assert_eq!(output.status.code(), Some(3), "{output:?}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("AGY_ERROR: "), "{output:?}");
    let lines = limit_lines(&output);
    assert_eq!(lines.len(), 1, "{output:?}");
    assert!(
        lines[0].starts_with("agy usage limit (session)"),
        "{lines:?}"
    );
    assert!(lines[0].contains(" resets 20"), "{lines:?}");
}

/// A credits stop names its kind and states no reset.
#[cfg(unix)]
#[test]
fn a_credits_stop_names_credits_and_no_reset() {
    let run = AgyRun::new();
    let output = stopped_on(
        &run,
        r#"{"status":"RESOURCE_EXHAUSTED","retryable":false,"short_error":"Out of credits"}"#,
    );
    let lines = limit_lines(&output);
    assert_eq!(lines.len(), 1, "{output:?}");
    assert!(
        lines[0].starts_with("agy usage limit (credits)"),
        "{lines:?}"
    );
    assert!(!lines[0].contains(" resets "), "{lines:?}");
}

/// An `AGY_ERROR` report that is not a quota stop prints no limit line.
#[cfg(unix)]
#[test]
fn a_non_quota_agy_error_prints_no_usage_limit_line() {
    let run = AgyRun::new();
    let output = stopped_on(
        &run,
        r#"{"status":"UNAVAILABLE","code":503,"retryable":true,"short_error":"service unavailable"}"#,
    );
    assert_eq!(output.status.code(), Some(3), "{output:?}");
    assert!(limit_lines(&output).is_empty(), "{output:?}");
}

/// The commands amplihack registered under `event` in a workspace
/// `hooks.json` value, in either of agy's two handler shapes.
#[cfg(unix)]
fn owned_commands(file: &serde_json::Value, event: &str) -> Vec<String> {
    file["amplihack"][event]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|item| match item.get("hooks") {
            Some(serde_json::Value::Array(hooks)) => hooks.clone(),
            _ => vec![item.clone()],
        })
        .filter_map(|handler| handler["command"].as_str().map(str::to_string))
        .collect()
}

/// A launch writes amplihack's hooks into the step's workspace
/// `.agents/hooks.json` before agy starts, under agy's four events with the
/// agy hook protocol, and keeps the user's own hooks in the file.
#[cfg(unix)]
#[test]
fn amplihack_agy_delivers_its_hooks_in_the_workspace_file() {
    let run = AgyRun::new();
    fs::create_dir_all(run.work().join(".agents")).unwrap();
    fs::write(
        run.work().join(".agents/hooks.json"),
        r#"{"user-own": {"Stop": [{"type": "command", "command": "true"}]}}"#,
    )
    .unwrap();
    run.run(&["--subprocess-safe", "--", "-p", "hello"], &[]);
    let seen: serde_json::Value =
        serde_json::from_str(&run.read("hooks.json")).expect("agy saw a hooks.json");
    assert_eq!(
        seen["user-own"]["Stop"][0]["command"], "true",
        "the user's hooks are kept: {seen}"
    );
    let hooks = run.home().join(".local/bin/amplihack-hooks");
    for (event, sub) in [
        ("SessionStart", "session-start"),
        ("PreToolUse", "pre-tool-use"),
        ("PostToolUse", "post-tool-use"),
        ("Stop", "stop"),
    ] {
        let commands = owned_commands(&seen, event);
        assert!(
            commands
                .iter()
                .any(|c| c.contains("AMPLIHACK_HOOK_PROTOCOL=agy")
                    && c.contains(&hooks.display().to_string())
                    && c.ends_with(&format!(" {sub}"))),
            "{event} runs {sub} under the agy protocol: {commands:?}"
        );
    }
    for event in ["PreToolUse", "PostToolUse"] {
        assert_eq!(seen["amplihack"][event][0]["matcher"], "*", "{seen}");
    }
    // A second launch rewrites nothing and adds no duplicate.
    run.run(&["--subprocess-safe", "--", "-p", "again"], &[]);
    let again: serde_json::Value = serde_json::from_str(&run.read("hooks.json")).unwrap();
    assert_eq!(again, seen);
}

/// Whatever agy's global hooks file says, a launch writes the workspace entry
/// and leaves the global file as it is.
#[cfg(unix)]
#[test]
fn the_global_hooks_file_never_replaces_the_workspace_entry() {
    let run = AgyRun::new();
    let global = run.home().join(".gemini/config/hooks.json");
    fs::create_dir_all(global.parent().unwrap()).unwrap();
    for text in [
        r#"{"amplihack": {}}"#,
        r#"{"amplihack": {"Stop": [{"type": "command", "command": "x stop"}]}}"#,
    ] {
        fs::write(&global, text).unwrap();
        let _ = fs::remove_dir_all(run.work().join(".agents"));
        let _ = fs::remove_file(run.rec.join("hooks.json"));
        run.run(&["--subprocess-safe", "--", "-p", "hello"], &[]);
        let seen: serde_json::Value =
            serde_json::from_str(&run.read("hooks.json")).expect("agy saw a hooks.json");
        assert_eq!(owned_commands(&seen, "PreToolUse").len(), 1, "{seen}");
        assert_eq!(fs::read_to_string(&global).unwrap(), text);
    }
}

/// A repository that tracks `.agents/hooks.json` gets no change to commit
/// from a launch: the recipes' own staging step stages nothing of it. agy still
/// gets amplihack's hooks, in a private folder that is gone once agy exits.
#[cfg(unix)]
#[test]
fn a_tracked_hooks_file_is_not_changed_and_agy_still_gets_the_hooks() {
    for below in ["", "crates/one"] {
        let run = AgyRun::new();
        let work = run.work();
        fs::remove_dir_all(work.join(".git")).unwrap();
        git(&work, &["init", "-q"]);
        let cwd = work.join(below);
        fs::create_dir_all(&cwd).unwrap();
        fs::create_dir_all(work.join(".agents")).unwrap();
        let theirs = "{\"user-own\": {\"Stop\": []}}\n";
        fs::write(work.join(".agents/hooks.json"), theirs).unwrap();
        git(&work, &["add", ".agents/hooks.json"]);
        git(&work, &["config", "user.name", "t"]);
        git(&work, &["config", "user.email", "t@example.invalid"]);
        git(&work, &["commit", "-q", "-m", "hooks"]);
        let output = run
            .command(&["--subprocess-safe", "--", "-p", "hello"], &[])
            .current_dir(&cwd)
            .output()
            .expect("run amplihack agy");
        assert!(output.status.success(), "{output:?}");

        assert_eq!(staged_agents_files(&work), "", "started in {below:?}");
        assert_eq!(
            fs::read_to_string(work.join(".agents/hooks.json")).unwrap(),
            theirs
        );

        let added: serde_json::Value = serde_json::from_str(&run.read("added-hooks.json"))
            .expect("agy got a folder with amplihack's hooks");
        for event in ["SessionStart", "PreToolUse", "PostToolUse", "Stop"] {
            assert!(
                !owned_commands(&added, event).is_empty(),
                "{event}: {added}"
            );
        }
        let folder = run.read("hooks-folder");
        assert!(
            !std::path::Path::new(folder.trim()).exists(),
            "the private folder is removed: {folder}"
        );
    }
}

/// The files under an `.agents` folder that the recipes' own staging step
/// stages in the repository at `work`.
#[cfg(unix)]
fn staged_agents_files(work: &std::path::Path) -> String {
    let helper = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../amplifier-bundle/tools/workflow_stage_changes.sh");
    let staged = Command::new("bash")
        .args(["-c", ". \"$1\" && stage_workflow_changes", "stage"])
        .arg(&helper)
        .current_dir(work)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .output()
        .expect("run the staging step");
    assert!(staged.status.success(), "{staged:?}");
    git(
        work,
        &[
            "diff",
            "--cached",
            "--name-only",
            "--",
            ":(glob)**/.agents/**",
        ],
    )
}

/// A folder that becomes a repository after a launch wrote the hooks file in
/// it: the next launch excludes the file, so the recipes' staging step does
/// not stage it, and agy still gets the hooks from it.
#[cfg(unix)]
#[test]
fn a_hooks_file_older_than_its_repository_is_not_staged() {
    let run = AgyRun::new();
    let work = run.work();
    fs::remove_dir_all(work.join(".git")).unwrap();
    let launch = ["--subprocess-safe", "--", "-p", "hello"];
    run.run(&launch, &[]);
    assert!(work.join(".agents/hooks.json").is_file());

    git(&work, &["init", "-q"]);
    fs::write(work.join("a.txt"), "a\n").unwrap();
    fs::remove_file(run.rec.join("hooks.json")).unwrap();
    run.run(&launch, &[]);

    assert_eq!(staged_agents_files(&work), "");
    assert_eq!(git(&work, &["diff", "--cached", "--name-only"]), "a.txt\n");
    let seen: serde_json::Value =
        serde_json::from_str(&run.read("hooks.json")).expect("agy saw a hooks.json");
    assert_eq!(owned_commands(&seen, "PreToolUse").len(), 1, "{seen}");
    assert_eq!(run.read("hooks-folder"), "", "no private folder is needed");
}

/// The lines `amplihack agy` printed about hooks it did not add.
#[cfg(unix)]
fn hook_warnings(output: &Output) -> Vec<String> {
    String::from_utf8_lossy(&output.stderr)
        .lines()
        .filter(|l| l.starts_with("amplihack: warning: ") && l.contains("hooks"))
        .map(str::to_string)
        .collect()
}

/// With no hooks binary, or one whose path cannot go in a hook command, the
/// launch goes on and says in one line on stderr that agy has no amplihack
/// hooks, why, and what puts them in place.
#[cfg(unix)]
#[test]
fn a_launch_with_no_usable_hooks_binary_says_so_and_goes_on() {
    use std::os::unix::fs::PermissionsExt;
    let run = AgyRun::new();
    fs::remove_file(run.home().join(".local/bin/amplihack-hooks")).unwrap();
    let missing = run.dir.path().join("missing/amplihack-hooks");
    let unsafe_path = run.dir.path().join("un safe/amplihack-hooks");
    fs::create_dir_all(unsafe_path.parent().unwrap()).unwrap();
    fs::write(&unsafe_path, "#!/bin/sh\nexit 0\n").unwrap();
    fs::set_permissions(&unsafe_path, fs::Permissions::from_mode(0o755)).unwrap();
    for bin in [&missing, &unsafe_path] {
        let bin = bin.to_str().unwrap();
        let env = [("AMPLIHACK_AMPLIHACK_HOOKS_BINARY_PATH", bin)];
        for args in [
            &["--subprocess-safe", "--", "-p", "hello"][..],
            &["--subprocess-safe", "--", "--model", "m-3827"][..],
        ] {
            let _ = fs::remove_file(run.rec.join("argv"));
            let output = run.run(args, &env);
            assert!(!run.argv().is_empty(), "agy ran: {output:?}");
            let lines = hook_warnings(&output);
            assert_eq!(lines.len(), 1, "{output:?}");
            assert!(lines[0].contains("amplihack install"), "{lines:?}");
            assert!(lines[0].contains(bin), "the reason is named: {lines:?}");
        }
        // A subcommand that runs no agent needs no hooks.
        let output = run.run(&["--subprocess-safe", "--", "models"], &env);
        assert!(hook_warnings(&output).is_empty(), "{output:?}");
    }
    assert!(!run.work().join(".agents").exists());
    // With a usable binary there is nothing to say.
    let output = AgyRun::new().run(&["--subprocess-safe", "--", "-p", "hello"], &[]);
    assert!(hook_warnings(&output).is_empty(), "{output:?}");
}

/// Stage two skills (one of them nested) and an agent from the default lists
/// under the private HOME's installed framework, and one of each that the
/// default lists leave out.
#[cfg(unix)]
fn stage_framework(run: &AgyRun) -> PathBuf {
    let staged = run.home().join(".amplihack/.claude");
    for skill in ["default-workflow", "group/pr-guide", "not-listed-3827"] {
        let dir = staged.join("skills").join(skill);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("SKILL.md"),
            "---\nname: s\ndescription: d\n---\nbody\n",
        )
        .unwrap();
    }
    for agent in ["core/reviewer", "core/not-listed-3827"] {
        let file = staged.join("agents").join(format!("{agent}.md"));
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, "---\nname: a\ndescription: d\n---\nbody\n").unwrap();
    }
    staged
}

/// The names a discovery manifest of the staged framework lists.
#[cfg(unix)]
fn listed(staged: &std::path::Path, manifest: &str) -> (String, Vec<String>) {
    let text = fs::read_to_string(staged.join(".agents").join(manifest)).expect(manifest);
    let value: serde_json::Value = serde_json::from_str(&text).unwrap();
    let entry = &value["entries"][0];
    let names = entry["include_only"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|n| n.as_str().map(str::to_string))
        .collect();
    (
        entry["path"].as_str().unwrap_or_default().to_string(),
        names,
    )
}

#[cfg(unix)]
fn git(dir: &std::path::Path, args: &[&str]) -> String {
    let output = amplihack_git::command_in(dir)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("run git");
    assert!(output.status.success(), "{output:?}");
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// A launch adds the installed framework to agy's workspace, with discovery
/// manifests that name the skills and agents on the user's lists. agy reads
/// no skill from outside a workspace folder, so the folder itself is added.
#[cfg(unix)]
#[test]
fn amplihack_agy_adds_the_installed_skills_and_agents_to_the_workspace() {
    let run = AgyRun::new();
    let staged = stage_framework(&run);
    let staged_arg = staged.to_string_lossy().into_owned();
    for args in [
        &["--subprocess-safe", "--", "-p", "hello"][..],
        &["--subprocess-safe", "--", "--model", "m-3827"][..],
        &["--subprocess-safe"][..],
    ] {
        run.run(args, &[]);
        let argv = run.argv();
        assert!(
            argv.windows(2)
                .any(|w| w[0] == "--add-dir" && w[1] == staged_arg),
            "{args:?}: {argv:?}"
        );
    }
    assert_eq!(
        listed(&staged, "skills.json"),
        (
            "skills".to_string(),
            vec!["default-workflow".to_string(), "group/pr-guide".to_string()]
        )
    );
    assert_eq!(
        listed(&staged, "agents.json"),
        ("agents".to_string(), vec!["core/reviewer.md".to_string()])
    );

    // A skill gone from the install leaves the manifest at the next launch.
    fs::remove_dir_all(staged.join("skills/group")).unwrap();
    run.run(&["--subprocess-safe", "--", "-p", "again"], &[]);
    assert_eq!(listed(&staged, "skills.json").1, ["default-workflow"]);
}

/// A subcommand of agy's keeps its place as the first argument.
#[cfg(unix)]
#[test]
fn an_agy_subcommand_gets_no_added_folder() {
    let run = AgyRun::new();
    stage_framework(&run);
    for sub in ["models", "acp"] {
        run.run(&["--subprocess-safe", "--", sub], &[]);
        assert_eq!(run.argv(), [sub]);
    }
}

/// What amplihack writes for agy never shows up as a change to commit, also
/// when the step starts in a folder below the root of the checkout.
#[cfg(unix)]
#[test]
fn the_files_written_for_agy_are_not_changes_to_commit() {
    for below in ["", "crates/one"] {
        let run = AgyRun::new();
        stage_framework(&run);
        let work = run.work();
        fs::remove_dir_all(work.join(".git")).unwrap();
        git(&work, &["init", "-q"]);
        let cwd = work.join(below);
        fs::create_dir_all(&cwd).unwrap();
        let output = run
            .command(&["--subprocess-safe", "--", "-p", "hello"], &[])
            .current_dir(&cwd)
            .output()
            .expect("run amplihack agy");
        assert!(output.status.success(), "{output:?}");
        // One file for the checkout: agy reads the root's from below too.
        assert!(work.join(".agents/hooks.json").is_file());
        assert_eq!(cwd.join(".agents/hooks.json").is_file(), below.is_empty());
        assert_eq!(
            git(
                &work,
                &[
                    "status",
                    "--porcelain",
                    "--untracked-files=all",
                    "--",
                    ":(glob)**/.agents/**",
                ],
            ),
            "",
            "started in {below:?}"
        );
    }
}
