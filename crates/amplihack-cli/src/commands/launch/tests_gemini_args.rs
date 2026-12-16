//! Issue #3819: `amplihack gemini` turns the recipe runner's generic agent
//! argv into Gemini CLI flags, keeps prompt text out of argv, and never
//! widens a caller's own approval or output choice.

use super::gemini_args::{GEMINI_HELP_FIXTURE, has_approval_choice, rewrite_gemini_passthrough};
use super::passthrough_rewrite::PromptBlock;
use amplihack_utils::prompt_delivery::{FILE_REFERENCE_PREFIX, FILE_REFERENCE_TEMPLATE};

fn s(args: &[&str]) -> Vec<String> {
    args.iter().map(|a| a.to_string()).collect()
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
    let out =
        rewrite_gemini_passthrough(&s(&["--add-dir", "/work", "--add-dir=/other"]), None).unwrap();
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
    let out = rewrite_gemini_passthrough(&s(&["-p", "secret task text"]), None).unwrap();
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

    let out = rewrite_gemini_passthrough(&s(&["-p", &pointer]), Some("GUIDANCE")).unwrap();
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

#[test]
fn runner_pointer_without_guidance_is_passed_on_unchanged() {
    let pointer = FILE_REFERENCE_TEMPLATE.replace("{path}", "/tmp/x/prompt.md");
    let out = rewrite_gemini_passthrough(&s(&["-p", &pointer]), None).unwrap();
    assert_eq!(value_after(&out.args, "-p"), Some(pointer.as_str()));
    assert_eq!(out.prompt_block, PromptBlock::Absent);
}

#[test]
fn unreadable_runner_pointer_with_guidance_is_a_recorded_drop() {
    let pointer = FILE_REFERENCE_TEMPLATE.replace("{path}", "/nonexistent/3819/prompt.md");
    let out = rewrite_gemini_passthrough(&s(&["-p", &pointer]), Some("GUIDANCE")).unwrap();
    assert_eq!(value_after(&out.args, "-p"), Some(pointer.as_str()));
    assert_eq!(out.prompt_block, PromptBlock::PromptFileNotCopied);
}

#[test]
fn headless_run_gets_yolo_approval_unless_the_caller_chose() {
    let out = rewrite_gemini_passthrough(&s(&["-p", "task"]), None).unwrap();
    assert_eq!(value_after(&out.args, "--approval-mode"), Some("yolo"));

    for own in [
        &["--approval-mode", "default"][..],
        &["--approval-mode=plan"][..],
        &["-y"][..],
        &["--yolo"][..],
    ] {
        let mut args = s(own);
        args.extend(s(&["-p", "task"]));
        let out = rewrite_gemini_passthrough(&args, None).unwrap();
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
    let out = rewrite_gemini_passthrough(&args, None).unwrap();
    assert_eq!(out.args, args);
}

#[test]
fn model_passes_through_on_a_headless_run() {
    let out = rewrite_gemini_passthrough(&s(&["--model", "gemini-2.5-flash", "-p", "task"]), None)
        .unwrap();
    assert_eq!(value_after(&out.args, "--model"), Some("gemini-2.5-flash"));
}

#[test]
fn arguments_after_double_dash_are_untouched() {
    let out = rewrite_gemini_passthrough(&s(&["--", "--add-dir", "/x", "-p", "t"]), None).unwrap();
    assert_eq!(out.args, s(&["--", "--add-dir", "/x", "-p", "t"]));
}

#[test]
fn a_second_prompt_flag_is_refused() {
    assert!(rewrite_gemini_passthrough(&s(&["-p", "a", "--prompt", "b"]), None).is_err());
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
    ] {
        assert!(GEMINI_HELP_FIXTURE.contains(flag), "{flag}");
    }
    assert!(GEMINI_HELP_FIXTURE.contains("yolo"));
}
