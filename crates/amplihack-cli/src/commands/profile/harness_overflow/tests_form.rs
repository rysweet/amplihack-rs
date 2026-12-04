//! Issue #1621: which Claude command lines are the recipe runner's form, and
//! the Codex launch built from one.

use super::Harness;
use super::form::{Form, envelope_prefix};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

fn form(args: &[&str]) -> Option<Form> {
    Form::parse(args)
}

#[test]
fn the_runners_claude_form_is_read() {
    let f = form(&["--system-prompt-file", "/run/p.md", "-p"]).unwrap();
    assert_eq!(f.system_prompt_file, PathBuf::from("/run/p.md"));
    assert_eq!(f.tier, None);

    let f = form(&[
        "--system-prompt-file",
        "/run/p.md",
        "-p",
        "--add-dir",
        ".",
        "--model",
        "fast",
    ])
    .unwrap();
    assert_eq!(f.tier.as_deref(), Some("fast"));

    let f = form(&[
        "--system-prompt-file=/run/p.md",
        "--print",
        "--model=strong",
    ])
    .unwrap();
    assert_eq!(f.system_prompt_file, PathBuf::from("/run/p.md"));
    assert_eq!(f.tier.as_deref(), Some("strong"));
}

#[test]
fn a_concrete_model_name_is_dropped() {
    let f = form(&["--system-prompt-file", "/run/p.md", "-p", "--model", "opus"]).unwrap();
    assert_eq!(f.tier, None);
}

#[test]
fn other_forms_are_not_the_runners() {
    // A prompt in the arguments.
    assert!(form(&["--system-prompt-file", "/run/p.md", "-p", "do it"]).is_none());
    // No system prompt file.
    assert!(form(&["-p"]).is_none());
    // Not a print launch.
    assert!(form(&["--system-prompt-file", "/run/p.md"]).is_none());
    // A stream on stdin.
    assert!(
        form(&[
            "--system-prompt-file",
            "/run/p.md",
            "-p",
            "--input-format",
            "stream-json"
        ])
        .is_none()
    );
}

#[test]
fn the_envelope_prefix_is_the_runners_codex_head() {
    assert_eq!(
        envelope_prefix(b"SYS"),
        b"# System instructions\nSYS\n\n# Task instructions\n".to_vec()
    );
}

#[test]
fn the_codex_launch_is_the_runners_codex_command_line() {
    let dir = tempfile::tempdir().unwrap();
    let sys = dir.path().join("p.md");
    std::fs::write(&sys, "SYSTEM").unwrap();
    let args = [
        "--system-prompt-file".to_string(),
        sys.display().to_string(),
        "-p".to_string(),
        "--model".to_string(),
        "standard".to_string(),
    ];
    let f = Form::parse(&args).unwrap();
    let out = Path::new("/rerun/1-2.final");
    let launch = f.launch(Harness::Codex, out).unwrap();
    let want: Vec<OsString> = [
        "codex",
        "--",
        "exec",
        "--output-last-message",
        "/rerun/1-2.final",
        "--model",
        "standard",
        "-",
    ]
    .into_iter()
    .map(OsString::from)
    .collect();
    assert_eq!(launch.args, want);
    assert_eq!(launch.prefix, envelope_prefix(b"SYSTEM"));
    assert_eq!(launch.harness, Harness::Codex);
}

#[test]
fn no_launch_without_an_adapter_or_a_readable_system_prompt() {
    let dir = tempfile::tempdir().unwrap();
    let sys = dir.path().join("p.md");
    std::fs::write(&sys, "SYSTEM").unwrap();
    let args = [
        "--system-prompt-file".to_string(),
        sys.display().to_string(),
        "-p".to_string(),
    ];
    let f = Form::parse(&args).unwrap();
    let out = Path::new("/rerun/1-2.final");
    assert!(f.launch(Harness::Copilot, out).is_none());
    assert!(f.launch(Harness::Claude, out).is_none());

    let link = dir.path().join("link.md");
    std::os::unix::fs::symlink(&sys, &link).unwrap();
    let args = [
        "--system-prompt-file".to_string(),
        link.display().to_string(),
        "-p".to_string(),
    ];
    let f = Form::parse(&args).unwrap();
    assert!(
        f.launch(Harness::Codex, out).is_none(),
        "a symlink is not followed"
    );

    let args = [
        "--system-prompt-file".to_string(),
        dir.path().join("missing.md").display().to_string(),
        "-p".to_string(),
    ];
    let f = Form::parse(&args).unwrap();
    assert!(f.launch(Harness::Codex, out).is_none());
}
