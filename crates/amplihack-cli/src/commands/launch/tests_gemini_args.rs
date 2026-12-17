//! Issue #3819: `amplihack gemini` turns the recipe runner's generic agent
//! argv into Gemini CLI flags, keeps prompt text out of argv, and never
//! widens a caller's own approval or output choice.

use super::gemini_args::{
    CONTINUED, GEMINI_HELP_FIXTURE, GeminiLaunch, MAX_LINE_UNITS, compose_prompt,
    has_approval_choice, has_skip_trust, rewrite_gemini_passthrough, split_long_lines,
};
use super::passthrough_rewrite::PromptBlock;
use amplihack_utils::prompt_delivery::{FILE_REFERENCE_PREFIX, FILE_REFERENCE_TEMPLATE};

fn s(args: &[&str]) -> Vec<String> {
    args.iter().map(|a| a.to_string()).collect()
}

const PLAIN: GeminiLaunch<'static> = GeminiLaunch {
    contract: None,
    guidance: None,
    trust_chosen: false,
};

fn guided(block: &'static str) -> GeminiLaunch<'static> {
    GeminiLaunch {
        guidance: Some(block),
        ..PLAIN
    }
}

fn pointer_target(pointer: &str) -> std::path::PathBuf {
    let (_, suffix) = FILE_REFERENCE_TEMPLATE.split_once("{path}").unwrap();
    let path = pointer
        .strip_prefix(FILE_REFERENCE_PREFIX)
        .and_then(|rest| rest.strip_suffix(suffix))
        .expect("a pointer sentence");
    std::path::PathBuf::from(path)
}

fn value_after<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    args.iter()
        .position(|a| a == flag)
        .and_then(|i| args.get(i + 1))
        .map(String::as_str)
}

#[test]
fn add_dir_becomes_include_directories() {
    let out = rewrite_gemini_passthrough(&s(&["--add-dir", "/work", "--add-dir=/other"]), &PLAIN)
        .unwrap();
    assert_eq!(
        out.args,
        s(&[
            "--include-directories",
            "/work",
            "--include-directories",
            "/other"
        ])
    );
}

#[test]
fn prompt_text_goes_to_a_private_file_named_by_a_pointer() {
    let out = rewrite_gemini_passthrough(&s(&["-p", "secret task text"]), &PLAIN).unwrap();
    assert!(
        !out.args.iter().any(|a| a.contains("secret task text")),
        "{:?}",
        out.args
    );
    let pointer = value_after(&out.args, "-p").expect("-p kept");
    let path = pointer_target(pointer);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "secret task text");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }
    // Gemini reads files only inside its workspace, so the private directory
    // is included.
    let dir = path.parent().unwrap().to_string_lossy().into_owned();
    assert_eq!(
        value_after(&out.args, "--include-directories"),
        Some(dir.as_str())
    );
}

#[test]
fn runner_pointer_is_copied_with_the_guidance_block_after_it() {
    let runner_dir = tempfile::tempdir().unwrap();
    let runner_file = runner_dir.path().join("prompt.md");
    std::fs::write(&runner_file, "the step prompt").unwrap();
    let pointer = FILE_REFERENCE_TEMPLATE.replace("{path}", &runner_file.to_string_lossy());

    let out = rewrite_gemini_passthrough(&s(&["-p", &pointer]), &guided("GUIDANCE")).unwrap();
    assert_eq!(out.prompt_block, PromptBlock::Added);
    let copy = pointer_target(value_after(&out.args, "-p").unwrap());
    assert_ne!(copy, runner_file);
    let text = std::fs::read_to_string(&copy).unwrap();
    assert!(text.starts_with("the step prompt"), "{text}");
    assert!(text.ends_with("GUIDANCE"), "{text}");
    assert_eq!(
        std::fs::read_to_string(&runner_file).unwrap(),
        "the step prompt"
    );
}

/// Gemini reads files only inside its workspace, so the runner's own file
/// is never handed over: it is always copied to the private directory.
#[test]
fn runner_pointer_without_guidance_is_still_copied() {
    let runner_dir = tempfile::tempdir().unwrap();
    let runner_file = runner_dir.path().join("prompt.md");
    std::fs::write(&runner_file, "the step prompt").unwrap();
    let pointer = FILE_REFERENCE_TEMPLATE.replace("{path}", &runner_file.to_string_lossy());
    let out = rewrite_gemini_passthrough(&s(&["-p", &pointer]), &PLAIN).unwrap();
    let copy = pointer_target(value_after(&out.args, "-p").unwrap());
    assert_ne!(copy, runner_file);
    assert_eq!(std::fs::read_to_string(&copy).unwrap(), "the step prompt");
    assert_eq!(out.prompt_block, PromptBlock::Absent);
    let dir = copy.parent().unwrap().to_string_lossy().into_owned();
    assert!(out.args.contains(&dir), "{:?}", out.args);
}

#[test]
fn unreadable_runner_pointer_with_guidance_is_a_recorded_drop() {
    let pointer = FILE_REFERENCE_TEMPLATE.replace("{path}", "/nonexistent/3819/prompt.md");
    let out = rewrite_gemini_passthrough(&s(&["-p", &pointer]), &guided("GUIDANCE")).unwrap();
    assert_eq!(value_after(&out.args, "-p"), Some(pointer.as_str()));
    assert_eq!(out.prompt_block, PromptBlock::PromptFileNotCopied);
}

#[test]
fn headless_run_gets_yolo_approval_unless_the_caller_chose() {
    let out = rewrite_gemini_passthrough(&s(&["-p", "task"]), &PLAIN).unwrap();
    assert_eq!(value_after(&out.args, "--approval-mode"), Some("yolo"));
    assert!(out.args.iter().any(|a| a == "--skip-trust"));

    for own in [
        &["--approval-mode", "default"][..],
        &["--approval-mode=plan"][..],
        &["-y"][..],
        &["--yolo"][..],
    ] {
        let mut args = s(own);
        args.extend(s(&["-p", "task"]));
        let out = rewrite_gemini_passthrough(&args, &PLAIN).unwrap();
        assert!(
            out.args.iter().any(|a| a == "--skip-trust"),
            "{own:?} -> {:?}",
            out.args
        );
        let count = out
            .args
            .iter()
            .filter(|a| a.starts_with("--approval-mode") || *a == "-y" || *a == "--yolo")
            .count();
        assert_eq!(count, 1, "{own:?} -> {:?}", out.args);
        assert!(!out.args.iter().any(|a| a == "yolo") || own.contains(&"yolo"));
    }
}

#[test]
fn interactive_launch_passes_arguments_through() {
    let args = s(&["--model", "gemini-2.5-pro", "--resume", "latest"]);
    let out = rewrite_gemini_passthrough(&args, &PLAIN).unwrap();
    assert_eq!(out.args, args);
}

#[test]
fn model_passes_through_on_a_headless_run() {
    let out =
        rewrite_gemini_passthrough(&s(&["--model", "gemini-2.5-flash", "-p", "task"]), &PLAIN)
            .unwrap();
    assert_eq!(value_after(&out.args, "--model"), Some("gemini-2.5-flash"));
}

#[test]
fn arguments_after_double_dash_are_untouched() {
    let out =
        rewrite_gemini_passthrough(&s(&["--", "--add-dir", "/x", "-p", "t"]), &PLAIN).unwrap();
    assert_eq!(out.args, s(&["--", "--add-dir", "/x", "-p", "t"]));
}

#[test]
fn a_second_prompt_flag_is_refused() {
    assert!(rewrite_gemini_passthrough(&s(&["-p", "a", "--prompt", "b"]), &PLAIN).is_err());
}

#[test]
fn approval_choice_detection() {
    assert!(has_approval_choice(&s(&["--approval-mode", "auto_edit"])));
    assert!(has_approval_choice(&s(&["--approval-mode=yolo"])));
    assert!(has_approval_choice(&s(&["-y"])));
    assert!(has_approval_choice(&s(&["--yolo"])));
    assert!(!has_approval_choice(&s(&["-p", "--yolo is in the prompt"])));
    assert!(!has_approval_choice(&s(&["--", "-y"])));
}

/// Every flag the rewrite emits is one the frozen `gemini --help` (0.74.0)
/// lists, so a Gemini CLI change shows up here first.
#[test]
fn emitted_flags_are_in_the_frozen_gemini_help() {
    for flag in [
        "--include-directories",
        "--approval-mode",
        "--prompt",
        "--model",
        "--yolo",
        "--output-format",
        "--skip-trust",
    ] {
        assert!(GEMINI_HELP_FIXTURE.contains(flag), "{flag}");
    }
    assert!(GEMINI_HELP_FIXTURE.contains("yolo"));
}

#[test]
fn a_trust_choice_in_the_environment_or_argv_is_kept() {
    let chosen = GeminiLaunch {
        trust_chosen: true,
        ..PLAIN
    };
    let out = rewrite_gemini_passthrough(&s(&["-p", "task"]), &chosen).unwrap();
    assert!(!out.args.iter().any(|a| a == "--skip-trust"));
    let out = rewrite_gemini_passthrough(&s(&["--skip-trust", "-p", "task"]), &PLAIN).unwrap();
    assert_eq!(out.args.iter().filter(|a| *a == "--skip-trust").count(), 1);
    // Folder trust is decided apart from the approval mode: a caller who
    // chose `plan` keeps it, and the run still starts.
    let out =
        rewrite_gemini_passthrough(&s(&["--approval-mode", "plan", "-p", "t"]), &PLAIN).unwrap();
    assert_eq!(value_after(&out.args, "--approval-mode"), Some("plan"));
    assert_eq!(out.args.iter().filter(|a| *a == "--skip-trust").count(), 1);
    // A prompt that reads like the flag is not the caller's choice.
    let out = rewrite_gemini_passthrough(&s(&["-p", "--skip-trust"]), &PLAIN).unwrap();
    assert_eq!(out.args.iter().filter(|a| *a == "--skip-trust").count(), 1);
}

#[test]
fn skip_trust_detection() {
    assert!(has_skip_trust(&s(&["--skip-trust", "-p", "t"])));
    assert!(!has_skip_trust(&s(&["-p", "--skip-trust"])));
    assert!(!has_skip_trust(&s(&["--", "--skip-trust"])));
}

#[test]
fn an_interactive_launch_gets_no_trust_or_approval_flags() {
    let out = rewrite_gemini_passthrough(&s(&["--model", "gemini-2.5-pro"]), &PLAIN).unwrap();
    assert_eq!(out.args, s(&["--model", "gemini-2.5-pro"]));
}

#[test]
fn the_contract_comes_before_the_task_and_guidance_after_it() {
    let launch = GeminiLaunch {
        contract: Some("CONTRACT\n"),
        guidance: Some("GUIDANCE"),
        trust_chosen: false,
    };
    let out = rewrite_gemini_passthrough(&s(&["-p", "TASK"]), &launch).unwrap();
    let text =
        std::fs::read_to_string(pointer_target(value_after(&out.args, "-p").unwrap())).unwrap();
    let (contract, task, guidance) = (
        text.find("CONTRACT").unwrap(),
        text.find("TASK").unwrap(),
        text.find("GUIDANCE").unwrap(),
    );
    assert!(contract < task && task < guidance, "{text}");
    assert_eq!(out.prompt_block, PromptBlock::Added);
}

#[test]
fn long_lines_are_split_so_the_reader_keeps_every_character() {
    let long = "é".repeat(MAX_LINE_UNITS * 2 + 5);
    let (out, split) = split_long_lines(&format!("short\n{long}\nend"));
    assert!(split);
    for line in out.lines() {
        assert!(line.encode_utf16().count() <= MAX_LINE_UNITS + CONTINUED.encode_utf16().count());
    }
    let rejoined = out.replace(&format!("{CONTINUED}\n"), "");
    assert_eq!(rejoined, format!("short\n{long}\nend"));
    // Characters outside the basic plane count twice, as Gemini counts them.
    let wide = "\u{1F600}".repeat(MAX_LINE_UNITS);
    let (out, _) = split_long_lines(&wide);
    assert!(
        out.lines()
            .all(|l| l.encode_utf16().count() <= MAX_LINE_UNITS + 2)
    );
}

#[test]
fn short_prompts_are_kept_byte_for_byte() {
    let task = "line one\n\nline two\n";
    assert_eq!(split_long_lines(task), (task.to_string(), false));
    assert_eq!(compose_prompt(task, &PLAIN), task);
    let long = "x".repeat(MAX_LINE_UNITS + 1);
    assert!(compose_prompt(&long, &PLAIN).starts_with("(Lines longer than"));
}

#[test]
fn a_headless_run_asks_for_json_unless_the_caller_chose_a_format() {
    let out = rewrite_gemini_passthrough(&s(&["-p", "task"]), &PLAIN).unwrap();
    assert_eq!(value_after(&out.args, "--output-format"), Some("json"));
    assert!(out.gemini_json);
    for chosen in [
        &["-o", "text"][..],
        &["--output-format", "stream-json"][..],
        &["--output-format=json"][..],
    ] {
        let mut args = s(chosen);
        args.extend(s(&["-p", "task"]));
        let out = rewrite_gemini_passthrough(&args, &PLAIN).unwrap();
        assert!(!out.gemini_json, "{chosen:?}");
        let formats = out
            .args
            .iter()
            .filter(|a| *a == "-o" || a.starts_with("--output-format"))
            .count();
        assert_eq!(formats, 1, "{chosen:?}: the caller's choice is kept alone");
    }
}

#[test]
fn an_interactive_launch_gets_no_output_format() {
    let out = rewrite_gemini_passthrough(&s(&["--model", "m"]), &PLAIN).unwrap();
    assert!(!out.gemini_json);
    assert!(!out.args.iter().any(|a| a == "--output-format"));
}

#[test]
fn a_prompt_reading_like_a_format_flag_is_not_a_choice() {
    let out = rewrite_gemini_passthrough(&s(&["-p", "-o"]), &PLAIN).unwrap();
    assert!(out.gemini_json);
}
