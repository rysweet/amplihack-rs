//! Issue #3827: `amplihack agy` turns the recipe runner's generic agent argv
//! into agy flags, keeps prompt text out of argv, and never widens a
//! caller's own permission choice.

use super::agy_args::{
    AGY_HELP_FIXTURE, AgyLaunch, SKIP_PERMISSIONS, agy_has_prompt_flag, compose_prompt,
    has_permission_choice, rewrite_agy_passthrough,
};
use super::passthrough_rewrite::PromptBlock;
use amplihack_utils::prompt_delivery::{FILE_REFERENCE_PREFIX, FILE_REFERENCE_TEMPLATE};

fn s(args: &[&str]) -> Vec<String> {
    args.iter().map(|a| a.to_string()).collect()
}

const PLAIN: AgyLaunch<'static> = AgyLaunch {
    contract: None,
    guidance: None,
    framework: None,
};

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
fn every_flag_the_rewrite_emits_is_in_agys_help() {
    let out = rewrite_agy_passthrough(&s(&["--add-dir", "/w", "-p", "task"]), &PLAIN).unwrap();
    for flag in out.args.iter().filter(|a| a.starts_with('-')) {
        assert!(
            AGY_HELP_FIXTURE.contains(&format!("  {flag} ")),
            "{flag} is not in agy --help"
        );
    }
}

#[test]
fn a_prompt_becomes_a_pointer_to_a_private_copy() {
    let out = rewrite_agy_passthrough(&s(&["-p", "secret task"]), &PLAIN).unwrap();
    assert!(!out.args.iter().any(|a| a.contains("secret task")));
    let pointer = value_after(&out.args, "-p").expect("-p");
    let file = pointer_target(pointer);
    assert!(file.ends_with("agy-prompt.md"));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "secret task");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    // agy may read the copy: its folder is added to the workspace.
    let dir = file.parent().unwrap().to_string_lossy().into_owned();
    assert_eq!(value_after(&out.args, "--add-dir"), Some(dir.as_str()));
}

#[test]
fn every_prompt_spelling_is_recognised() {
    for args in [
        s(&["--print", "t"]),
        s(&["--prompt", "t"]),
        s(&["--print=t"]),
        s(&["--prompt=t"]),
        s(&["-p=t"]),
    ] {
        assert!(agy_has_prompt_flag(&args), "{args:?}");
        let out = rewrite_agy_passthrough(&args, &PLAIN).unwrap();
        assert!(out.args.iter().any(|a| a == SKIP_PERMISSIONS), "{args:?}");
        assert!(
            !out.args.iter().any(|a| a == "t" || a.ends_with("=t")),
            "{args:?}"
        );
    }
}

#[test]
fn the_permission_flag_goes_before_the_callers_arguments() {
    let out = rewrite_agy_passthrough(&s(&["--model", "m", "-p", "t"]), &PLAIN).unwrap();
    let skip = out.args.iter().position(|a| a == SKIP_PERMISSIONS).unwrap();
    let prompt = out.args.iter().position(|a| a == "-p").unwrap();
    assert!(skip < prompt, "{:?}", out.args);
    assert_eq!(value_after(&out.args, "--model"), Some("m"));
}

#[test]
fn a_callers_permission_or_mode_choice_is_kept() {
    for own in [
        s(&["--dangerously-skip-permissions"]),
        s(&["--mode", "plan"]),
        s(&["--mode=accept-edits"]),
    ] {
        assert!(has_permission_choice(&own), "{own:?}");
        let mut args = own.clone();
        args.extend(s(&["-p", "t"]));
        let out = rewrite_agy_passthrough(&args, &PLAIN).unwrap();
        let skips = out.args.iter().filter(|a| *a == SKIP_PERMISSIONS).count();
        let expected = usize::from(own[0] == SKIP_PERMISSIONS);
        assert_eq!(skips, expected, "{:?}", out.args);
    }
}

#[test]
fn a_prompt_that_reads_like_a_flag_is_not_a_choice() {
    assert!(!has_permission_choice(&s(&["-p", "--mode"])));
    assert!(!has_permission_choice(&s(&["--", "--mode", "plan"])));
}

#[test]
fn an_interactive_launch_is_unchanged() {
    let args = s(&["--model", "m", "--add-dir", "/w"]);
    let out = rewrite_agy_passthrough(&args, &PLAIN).unwrap();
    assert_eq!(out.args, args);
    assert!(!agy_has_prompt_flag(&args));
}

#[test]
fn everything_after_the_separator_is_unchanged() {
    let args = s(&["--", "-p", "literal"]);
    let out = rewrite_agy_passthrough(&args, &PLAIN).unwrap();
    assert_eq!(out.args, args);
}

#[test]
fn a_second_prompt_is_refused_without_naming_its_text() {
    let err = rewrite_agy_passthrough(&s(&["-p", "alpha3827", "--print", "beta3827"]), &PLAIN)
        .unwrap_err()
        .to_string();
    assert!(err.contains("twice"), "{err}");
    assert!(
        !err.contains("alpha3827") && !err.contains("beta3827"),
        "{err}"
    );
}

#[test]
fn a_runner_pointer_is_copied_and_the_runner_file_is_left_alone() {
    let runner = tempfile::tempdir().unwrap();
    let file = runner.path().join("prompt.md");
    std::fs::write(&file, "runner task").unwrap();
    let pointer = FILE_REFERENCE_TEMPLATE.replace("{path}", &file.to_string_lossy());
    let out = rewrite_agy_passthrough(&s(&["-p", &pointer]), &PLAIN).unwrap();
    let copy = pointer_target(value_after(&out.args, "-p").unwrap());
    assert_ne!(copy, file);
    assert_eq!(std::fs::read_to_string(&copy).unwrap(), "runner task");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "runner task");
}

#[test]
fn an_unreadable_pointer_is_passed_on_and_the_guidance_drop_is_named() {
    let pointer = FILE_REFERENCE_TEMPLATE.replace("{path}", "/nonexistent/3827/prompt.md");
    let launch = AgyLaunch {
        guidance: Some("guidance block"),
        framework: None,
        ..PLAIN
    };
    let out = rewrite_agy_passthrough(&s(&["-p", &pointer]), &launch).unwrap();
    assert_eq!(value_after(&out.args, "-p"), Some(pointer.as_str()));
    assert_eq!(out.prompt_block, PromptBlock::PromptFileNotCopied);
    assert!(!out.args.iter().any(|a| a == "--add-dir"));
}

#[test]
fn the_copy_holds_contract_then_task_then_guidance() {
    let launch = AgyLaunch {
        contract: Some("CONTRACT 3827\n"),
        guidance: Some("GUIDANCE 3827"),
        framework: None,
    };
    let text = compose_prompt("TASK 3827", &launch);
    let c = text.find("CONTRACT 3827").unwrap();
    let t = text.find("TASK 3827").unwrap();
    let g = text.find("GUIDANCE 3827").unwrap();
    assert!(c < t && t < g, "{text}");
    let out = rewrite_agy_passthrough(&s(&["-p", "TASK 3827"]), &launch).unwrap();
    assert_eq!(out.prompt_block, PromptBlock::Added);
}

#[test]
fn a_long_line_is_kept_whole() {
    let line = "x".repeat(5_000);
    assert_eq!(compose_prompt(&line, &PLAIN), line);
}
