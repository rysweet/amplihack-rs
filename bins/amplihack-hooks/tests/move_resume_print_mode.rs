//! Issue #3791: `amplihack-hooks move-resume` under a print-mode Claude Code
//! step. Claude Code in print mode does not exit until its async hooks end,
//! so the hook must end at once there, before it claims the session's
//! waiter or arms a watch.
//!
//! A stand-in `claude -p` (`/bin/sh` named `claude`, with `-p` among its
//! arguments) runs the real hook binary on a `Stop` payload, with a private
//! HOME, auto-switch on and a stand-in rotator, so without the check the
//! hook would get past `rotator-down` to the claim and wait. The stand-in
//! returns the hook's exit status only after the hook has ended; the test
//! sets no timeout. A second step has no print flag but runs the hook with
//! an `sdk` `CLAUDE_CODE_ENTRYPOINT`, the value Claude Code sets at run time
//! for SDK sessions; the hook reads it from its own environment. The value
//! is set only on the hook's command inside the stand-in, so it is absent
//! from the stand-in's own `/proc/<pid>/environ`.
#![cfg(target_os = "linux")]

#[path = "support/limit_resume_harness.rs"]
mod harness;
#[path = "../../../tests/support/isolated_hook.rs"]
mod isolated_hook;

use amplihack_hooks::limit_resume::move_resume::NOT_INTERACTIVE;
use harness::{StandInRotator, field, private_dir, write_ledger};
use isolated_hook::HookSandbox;
use serde_json::json;
use std::fs;
use std::io::Write;
use std::os::unix::process::CommandExt;
use std::process::Stdio;

#[test]
fn a_print_mode_step_ends_its_move_resume_hook_at_once() {
    assert_step_ends_at_once(&["-p", "step-prompt"], None);
}

#[test]
fn an_sdk_entrypoint_in_the_hooks_environment_ends_it_at_once() {
    assert_step_ends_at_once(&["step-prompt"], Some("sdk-cli"));
}

/// Runs the hook under a stand-in `claude` with `args` after argv[0] and,
/// when given, `CLAUDE_CODE_ENTRYPOINT` set to `entrypoint` on the hook's
/// command only, not on the stand-in, and checks
/// that it ended at once with `not-interactive`.
fn assert_step_ends_at_once(args: &[&str], entrypoint: Option<&str>) {
    let sandbox = HookSandbox::new();
    let home = sandbox.home();
    private_dir(&home);
    let root = sandbox.profiles();
    private_dir(&root);
    write_ledger(&root, "stayed", -30);
    let _rotator = StandInRotator::start(&root);
    let empty_path = sandbox.root().join("empty-path");
    private_dir(&empty_path);

    let payload = json!({
        "hook_event_name": "Stop",
        "session_id": "3791-print-mode-step",
        "transcript_path": "/tmp/t.jsonl",
        "stop_hook_active": false
    })
    .to_string();

    let script = match entrypoint {
        Some(_) => "CLAUDE_CODE_ENTRYPOINT=\"$HOOK_ENTRYPOINT\" \"$HOOK\" move-resume; exit $?",
        None => "\"$HOOK\" move-resume; exit $?",
    };
    let mut claude = sandbox.command("/bin/sh");
    claude
        .arg0("claude")
        .args(["-c", script, "claude"])
        .args(args)
        .env("HOOK", env!("CARGO_BIN_EXE_amplihack-hooks"))
        .env("HOME", &home)
        .env("PATH", &empty_path)
        .env("AMPLIHACK_CLAUDE_PROFILE_ROOT", &root)
        .env("AMPLIHACK_CLAUDE_AUTO_SWITCH", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(e) = entrypoint {
        claude.env("HOOK_ENTRYPOINT", e);
    }
    let mut child = claude.spawn().unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        // The reader may exit before it reads everything; only a broken pipe is accepted.
        if let Err(e) = stdin.write_all(payload.as_bytes()) {
            assert_eq!(
                e.kind(),
                std::io::ErrorKind::BrokenPipe,
                "payload write failed: {e}"
            );
        }
    }
    let out = child.wait_with_output().unwrap();

    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let waiting = root.join(".auto-switch.d/resume/waiting");
    let markers = fs::read_dir(&waiting).map_or(0, Iterator::count);
    assert_eq!(markers, 0, "no waiter was claimed");
    let log = fs::read_to_string(root.join(".auto-switch.d/resume/resume.log")).unwrap();
    let lines: Vec<&str> = log.lines().collect();
    assert_eq!(lines.len(), 1, "one line");
    assert_eq!(field(lines[0], "detail"), Some(NOT_INTERACTIVE));
}
