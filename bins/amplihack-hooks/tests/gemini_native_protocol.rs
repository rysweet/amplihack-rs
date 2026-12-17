//! Issue #3819: the Gemini CLI hook contract at the multicall boundary.
//!
//! `amplihack gemini` registers each hook as
//! `env AMPLIHACK_HOOK_PROTOCOL=gemini <amplihack-hooks> <subcommand>`.
//! Gemini CLI 0.74.0 (hooks reference, `docs/hooks/reference.md` in its
//! package) sends `BeforeTool`, `AfterTool`, `BeforeAgent`, `AfterAgent`,
//! `SessionStart`, `SessionEnd` and `PreCompress` payloads with snake_case
//! fields, and reads `decision`/`reason` and
//! `hookSpecificOutput.additionalContext` back from one JSON object.
#[path = "../../../tests/support/isolated_hook.rs"]
mod isolated_hook;

use isolated_hook::HookSandbox;
use serde_json::{Value, json};
use std::io::Write;
use std::process::Stdio;

/// Runs one hook under the Gemini protocol in `sandbox` and returns its exit
/// code and the one JSON object on stdout.
fn run(sandbox: &HookSandbox, subcommand: &str, payload: &Value) -> (Option<i32>, Value) {
    let mut command = sandbox.command(env!("CARGO_BIN_EXE_amplihack-hooks"));
    command
        .arg(subcommand)
        .env("AMPLIHACK_HOOK_PROTOCOL", "gemini")
        .env("AMPLIHACK_AGENT_BINARY", "gemini");
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(payload.to_string().as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let value = serde_json::from_str(stdout.trim()).unwrap_or_else(|_| {
        panic!(
            "stdout is not one JSON object: {stdout:?}; stderr: {}",
            String::from_utf8_lossy(&output.stderr)
        )
    });
    (output.status.code(), value)
}

fn hook(subcommand: &str, payload: Value) -> Value {
    let sandbox = HookSandbox::new();
    let (code, value) = run(&sandbox, subcommand, &payload);
    assert_eq!(code, Some(0), "{value}");
    value
}

fn base(event: &str) -> Value {
    json!({
        "session_id": "gemini-session-3819",
        "transcript_path": "/nonexistent/gemini/session.json",
        "cwd": "/nonexistent/work",
        "hook_event_name": event,
        "timestamp": "2026-12-16T00:00:00.000Z",
    })
}

fn with(mut value: Value, fields: Value) -> Value {
    for (key, field) in fields.as_object().unwrap() {
        value[key] = field.clone();
    }
    value
}

#[test]
fn before_tool_refuses_a_shell_command_with_gemini_fields() {
    let out = hook(
        "pre-tool-use",
        with(
            base("BeforeTool"),
            json!({
                "tool_name": "run_shell_command",
                // The follow guard (#1794) runs first and needs no cwd.
                "tool_input": {"command": concat!("tail -f /dev/", "null")},
            }),
        ),
    );
    assert_eq!(out["decision"], "deny", "{out}");
    assert!(
        out["reason"].as_str().is_some_and(|r| !r.is_empty()),
        "{out}"
    );
    // Only fields Gemini documents for BeforeTool.
    for key in out.as_object().unwrap().keys() {
        assert!(
            ["decision", "reason", "systemMessage"].contains(&key.as_str()),
            "unexpected field {key} in {out}"
        );
    }
}

#[test]
fn before_tool_allows_an_ordinary_command() {
    let out = hook(
        "pre-tool-use",
        with(
            base("BeforeTool"),
            json!({"tool_name": "run_shell_command", "tool_input": {"command": "ls -la"}}),
        ),
    );
    assert_ne!(out["decision"], "deny", "{out}");
    assert!(out.get("version").is_none(), "{out}");
}

/// A BeforeTool payload the hook cannot read is refused, never let through,
/// as under the Codex protocol.
#[test]
fn before_tool_that_cannot_be_read_is_refused() {
    let out = hook(
        "pre-tool-use",
        with(
            base("BeforeTool"),
            json!({"tool_name": "run_shell_command"}),
        ),
    );
    assert_eq!(out["decision"], "deny", "{out}");
}

#[test]
fn after_agent_with_lock_mode_on_asks_gemini_to_continue() {
    let sandbox = HookSandbox::new();
    let locks = sandbox.project().join(".claude/runtime/locks");
    std::fs::create_dir_all(&locks).unwrap();
    std::fs::write(locks.join(".lock_active"), "").unwrap();
    std::fs::write(locks.join(".lock_message"), "keep going on 3819").unwrap();
    let payload = with(
        base("AfterAgent"),
        json!({"prompt": "p", "prompt_response": "r", "stop_hook_active": false}),
    );
    let (code, out) = run(&sandbox, "stop", &payload);
    assert_eq!(code, Some(0));
    assert_eq!(out["decision"], "deny", "{out}");
    assert_eq!(out["reason"], "keep going on 3819", "{out}");
}

#[test]
fn after_agent_without_lock_mode_lets_the_turn_end() {
    let out = hook(
        "stop",
        with(
            base("AfterAgent"),
            json!({"prompt": "p", "prompt_response": "r", "stop_hook_active": false}),
        ),
    );
    assert_ne!(out["decision"], "deny", "{out}");
    assert!(out.get("version").is_none(), "{out}");
}

#[test]
fn session_end_and_pre_compress_carry_no_flow_control() {
    for (subcommand, event, fields) in [
        (
            "session-stop-event",
            "SessionEnd",
            json!({"reason": "exit"}),
        ),
        ("pre-compact", "PreCompress", json!({"trigger": "auto"})),
    ] {
        let out = hook(subcommand, with(base(event), fields));
        for key in ["decision", "continue", "version"] {
            assert!(out.get(key).is_none(), "{subcommand}: {out}");
        }
    }
}

#[test]
fn an_event_gemini_adds_later_is_an_empty_object() {
    assert_eq!(hook("stop", base("BeforeModel")), json!({}));
}

/// Without the marker the same payload is not read as Gemini's: the default
/// protocol answers, so the marker alone selects the Gemini shapes.
#[test]
fn only_the_marker_selects_the_gemini_protocol() {
    let sandbox = HookSandbox::new();
    let mut command = sandbox.command(env!("CARGO_BIN_EXE_amplihack-hooks"));
    let mut child = command
        .arg("pre-tool-use")
        .env("AMPLIHACK_AGENT_BINARY", "gemini")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(
            with(
                base("BeforeTool"),
                json!({"tool_name": "run_shell_command", "tool_input": {"command": "ls"}}),
            )
            .to_string()
            .as_bytes(),
        )
        .unwrap();
    let output = child.wait_with_output().unwrap();
    let out: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(out, json!({"version": 1}));
}
