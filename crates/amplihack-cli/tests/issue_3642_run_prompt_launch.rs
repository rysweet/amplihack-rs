//! Issue #3642: the real launch command moves a marked goal turn's goal and
//! task text to the Claude system prompt, and otherwise passes the prompt on
//! as it arrived.
//!
//! The unit tests in `src/commands/launch/tests_claude_run_prompt.rs` call
//! the plan and settle functions directly. This test covers the launcher
//! around them: reading a prompt from stdin whole, replacing the payload, and
//! not forwarding stdin a second time. It runs the real `amplihack` binary,
//! which is built in another package and so is reachable only from this
//! integration crate, in the form the recipe runner uses for an agent step:
//! `amplihack claude --subprocess-safe -- --system-prompt-file <file> -p
//! --add-dir .` with the whole prompt on stdin.
//!
//! The stand-in `claude` is written under the fixture's own temporary folder.
//! It records its arguments, its stdin and the text of the file passed with
//! `--append-system-prompt-file`. One guidance entry, written by the real
//! `recipe guide`, is in the run's guidance folder, so every launch also
//! places the guidance block, as a goal turn's launch does.
//!
//! Four launches of the same prompt:
//! - `base`: no switch, no mark and no folder;
//! - `off`: the mark and the folder set, the switch not set;
//! - `on`: the switch, the mark and the folder set;
//! - `no-task`: as `on`, with a folder that has `GOAL` and no `TASK`.
//!
//! Two more launches send a prompt of white space only, as `base` and as
//! `on`, and compare what the stand-in receives.
//!
//! The assertions compare bytes, file contents and positions. None compares
//! the wording of a notice, and there is no timer or retry.

#![cfg(unix)]

use crate::support::recipe_guide::{BEGIN, END, GuideFixture, private_dir, show, written_lines};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

const SWITCH: &str = "AMPLIHACK_CLAUDE_STEP_SETTINGS";
const MARK: &str = "AMPLIHACK_CLAUDE_RUN_PROMPT";
const DIR: &str = "AMPLIHACK_RUN_PROMPT_DIR";

const GOAL: &str = "GOAL-3642: get the pull request merged under the owner's conditions.\n\
                    1. Work to the owner's conditions.\n2. Judge readiness from the reading.\n";
const TASK: &str = "TASK-3642: the launcher caches a goal turn's fixed text.\n\
                    Conditions: behaviour tests only.\n";
const NOTES: &str = "NOTES-3642 from the loop";
const READING: &str = "{\"pr\":{\"body\":\"READING-3642 pull request body\",\"head\":\"aaa111\"}}";
const PREVIOUS: &str = "PREVIOUS-3642 the last turn pushed a fix";
const GUIDANCE: &str = "GUIDANCE-3642 hold the merge";

/// Answers `--version`; otherwise writes its arguments, NUL-separated, to
/// `argv.$STEP`, a copy of the `--append-system-prompt-file` file to
/// `append.$STEP`, and all of stdin to `stdin.$STEP`.
const STAND_IN: &str = r#"#!/bin/sh
case "$1" in
  --version) echo '2.1.319 (Claude Code)'; exit 0 ;;
esac
: > "$RECORD_DIR/argv.$STEP"
prev=
for a in "$@"; do
  printf '%s\0' "$a" >> "$RECORD_DIR/argv.$STEP"
  if [ "$prev" = --append-system-prompt-file ]; then
    cat -- "$a" > "$RECORD_DIR/append.$STEP"
  fi
  prev=$a
done
cat > "$RECORD_DIR/stdin.$STEP"
exit 0
"#;

/// The `decide` step's prompt from the bundled goal turn recipe, with its
/// values filled in as the recipe runner fills them.
fn turn_prompt() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../amplifier-bundle/recipes/autodrive-goal-turn.yaml");
    let recipe: serde_yaml::Value =
        serde_yaml::from_str(&fs::read_to_string(path).unwrap()).unwrap();
    let decide = recipe["steps"]
        .as_sequence()
        .unwrap()
        .iter()
        .find(|s| s["id"].as_str() == Some("decide"))
        .expect("the recipe has a decide step");
    let mut prompt = decide["prompt"].as_str().unwrap().to_string();
    for (name, value) in [
        ("turn_merge_authority", "{\"effective\":false}"),
        ("goal_text", GOAL),
        ("task_description", TASK),
        ("goal_notes", NOTES),
        ("turn_reading", READING),
        ("previous_record", PREVIOUS),
        ("repo_path", "/work/checkout"),
    ] {
        prompt = prompt.replace(&format!("{{{{{name}}}}}"), value);
    }
    assert!(!prompt.contains("{{"), "every template value is filled");
    prompt
}

struct Setup {
    f: GuideFixture,
    claude: PathBuf,
    agent_file: PathBuf,
    guidance: PathBuf,
}

/// What one launch gave the stand-in.
struct Launch {
    out: Output,
    argv: Vec<u8>,
    stdin: Vec<u8>,
    append: Vec<u8>,
}

fn setup() -> Setup {
    let f = GuideFixture::new();
    let run = f.make_run("r-3642", "c-3642");
    let o = f.guide_text(&["r-3642"], GUIDANCE);
    assert!(o.status.success(), "{}", show(&o));
    assert_eq!(written_lines(&o).len(), 1, "{}", show(&o));
    let standin = f.root.join("claude-standin");
    private_dir(&standin);
    let claude = standin.join("claude");
    crate::support::exec_stub::write_executable(&claude, STAND_IN, 0o755);
    let agent_file = f.root.join("builder.md");
    fs::write(&agent_file, "agent: amplihack:core:builder\n").unwrap();
    Setup {
        f,
        claude,
        agent_file,
        guidance: run.join("guidance"),
    }
}

/// The goal loop's folder, with `GOAL` and, when given, `TASK` in it.
fn loop_dir(s: &Setup, name: &str, task: Option<&str>) -> PathBuf {
    let dir = s.f.root.join(name);
    private_dir(&dir);
    fs::write(dir.join("GOAL"), GOAL).unwrap();
    if let Some(task) = task {
        fs::write(dir.join("TASK"), task).unwrap();
    }
    dir
}

fn launch(s: &Setup, step: &str, vars: &[(&str, &Path)], prompt: &str) -> Launch {
    let agent_file = s.agent_file.to_str().unwrap();
    let mut c = s.f.amplihack(&[
        "claude",
        "--subprocess-safe",
        "--",
        "--system-prompt-file",
        agent_file,
        "-p",
        "--add-dir",
        ".",
    ]);
    c.env("STEP", step)
        .env("AMPLIHACK_CLAUDE_BINARY_PATH", &s.claude)
        .env("AMPLIHACK_AGENT_BINARY", "claude")
        .env("AMPLIHACK_RUN_GUIDANCE_DIRS", &s.guidance);
    for name in [SWITCH, MARK, DIR] {
        c.env_remove(name);
    }
    for (name, value) in vars {
        c.env(name, value);
    }
    let out = s.f.run_with_stdin(c, Some(prompt.as_bytes()));
    let record = |kind: &str| {
        let path = s.f.records.join(format!("{kind}.{step}"));
        fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}\n{}", path.display(), show(&out)))
    };
    Launch {
        argv: record("argv"),
        stdin: record("stdin"),
        append: record("append"),
        out,
    }
}

fn find(haystack: &[u8], needle: &str) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|w| w == needle.as_bytes())
}

/// `left` and `right` are the same bytes; a difference is shown with the
/// bytes around it.
fn assert_same(left: &[u8], right: &[u8], what: &str) {
    if left == right {
        return;
    }
    let at = left
        .iter()
        .zip(right)
        .position(|(a, b)| a != b)
        .unwrap_or(left.len().min(right.len()));
    let around = |b: &[u8]| {
        String::from_utf8_lossy(&b[at.saturating_sub(60)..b.len().min(at + 60)]).into_owned()
    };
    panic!(
        "{what} differ at byte {at} ({} and {} bytes):\n{:?}\n{:?}",
        left.len(),
        right.len(),
        around(left),
        around(right)
    );
}

/// The arguments recorded by the stand-in, without the value after
/// `--append-system-prompt-file`, which is a path of the launch's own.
fn args_without_append_path(argv: &[u8]) -> Vec<&[u8]> {
    let mut args: Vec<&[u8]> = argv.split(|b| *b == 0).collect();
    if let Some(i) = args
        .iter()
        .position(|a| *a == b"--append-system-prompt-file".as_slice())
    {
        args.remove(i + 1);
    }
    args
}

fn at(haystack: &[u8], needle: &str) -> usize {
    find(haystack, needle).unwrap_or_else(|| {
        panic!(
            "{needle:?} is not in:\n{}",
            String::from_utf8_lossy(haystack)
        )
    })
}

#[test]
fn a_marked_goal_turn_launch_moves_only_the_goal_and_task_and_otherwise_passes_the_prompt_on() {
    let s = setup();
    let prompt = turn_prompt();
    let on = Path::new("1");
    let both = loop_dir(&s, "loop-both", Some(TASK));
    let goal_only = loop_dir(&s, "loop-goal-only", None);

    let base = launch(&s, "base", &[], &prompt);
    let off = launch(&s, "off", &[(MARK, on), (DIR, &both)], &prompt);
    let moved = launch(&s, "on", &[(SWITCH, on), (MARK, on), (DIR, &both)], &prompt);
    let no_task = launch(
        &s,
        "no-task",
        &[(SWITCH, on), (MARK, on), (DIR, &goal_only)],
        &prompt,
    );
    for l in [&base, &off, &moved, &no_task] {
        assert!(l.out.status.success(), "{}", show(&l.out));
    }

    // The baseline: the prompt as sent, then the guidance block once.
    assert!(base.stdin.starts_with(prompt.as_bytes()));
    assert!(at(&base.stdin, BEGIN) >= prompt.len());
    assert!(at(&base.stdin, GUIDANCE) > at(&base.stdin, BEGIN));
    assert!(base.stdin.trim_ascii_end().ends_with(END.as_bytes()));

    // Switch off: the same stdin bytes, the same arguments and the same
    // appended file as a launch without the mark.
    assert_same(&off.stdin, &base.stdin, "off and base stdin");
    assert_same(&off.argv, &base.argv, "off and base arguments");
    assert_same(&off.append, &base.append, "off and base appended files");

    // Switch on: stdin has no goal or task text, and still has the
    // reading, the previous record and the guidance block after them.
    for text in [GOAL.trim(), TASK.trim()] {
        assert_eq!(find(&moved.stdin, text), None, "{text:?} left stdin");
    }
    let begin = at(&moved.stdin, BEGIN);
    assert!(at(&moved.stdin, READING) < begin);
    assert!(at(&moved.stdin, PREVIOUS) < begin);
    assert!(at(&moved.stdin, GUIDANCE) > begin);
    assert!(moved.stdin.trim_ascii_end().ends_with(END.as_bytes()));
    // Everything else in stdin is the bytes of the launch without the mark:
    // all before the goal, all between the goal and the task, and all after
    // the task, the guidance block included.
    let goal_in_base = at(&base.stdin, GOAL.trim());
    let goal_end = goal_in_base + GOAL.trim().len();
    let task_in_base = at(&base.stdin, TASK.trim());
    let task_end = task_in_base + TASK.trim().len();
    assert!(moved.stdin.starts_with(&base.stdin[..goal_in_base]));
    assert!(moved.stdin.ends_with(&base.stdin[task_end..]));
    let between = &base.stdin[goal_end..task_in_base];
    let middle = &moved.stdin[goal_in_base..moved.stdin.len() - (base.stdin.len() - task_end)];
    assert!(
        middle.windows(between.len()).any(|w| w == between),
        "the text between the goal and the task is kept"
    );
    // The arguments are those of the launch without the mark, apart from the
    // path of the appended file.
    assert_eq!(
        args_without_append_path(&moved.argv),
        args_without_append_path(&base.argv)
    );
    // The appended file: the contract a launch without the mark appends,
    // then the goal, then the task, and nothing from the reading, the
    // previous record or the guidance.
    let contract = base.append.trim_ascii_end();
    assert!(!contract.is_empty());
    assert!(moved.append.starts_with(contract));
    let goal_at = at(&moved.append, GOAL.trim());
    assert!(goal_at >= contract.len());
    assert!(at(&moved.append, TASK.trim()) > goal_at);
    for text in [READING, PREVIOUS, GUIDANCE] {
        assert_eq!(find(&moved.append, text), None, "{text:?} in the file");
    }

    // Switch on and no TASK file: the prompt goes on unchanged, with the
    // same arguments and appended file as a launch without the mark.
    assert_same(&no_task.stdin, &base.stdin, "no-task and base stdin");
    assert_same(&no_task.argv, &base.argv, "no-task and base arguments");
    assert_same(
        &no_task.append,
        &base.append,
        "no-task and base appended files",
    );

    // A prompt of white space only: with the switch on, the stand-in
    // receives the same stdin bytes and arguments as without the mark, and
    // no guidance block follows the blank prompt.
    let blank = "\n \n";
    let blank_base = launch(&s, "blank-base", &[], blank);
    let blank_on = launch(
        &s,
        "blank-on",
        &[(SWITCH, on), (MARK, on), (DIR, &both)],
        blank,
    );
    for l in [&blank_base, &blank_on] {
        assert!(l.out.status.success(), "{}", show(&l.out));
    }
    assert_eq!(find(&blank_base.stdin, BEGIN), None);
    assert_same(&blank_on.stdin, &blank_base.stdin, "blank stdin");
    assert_same(&blank_on.argv, &blank_base.argv, "blank arguments");
    assert_same(&blank_on.append, &blank_base.append, "blank appended files");
}
