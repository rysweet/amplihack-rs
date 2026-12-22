//! Issue #3827: the agy hook contract at the multicall boundary.
//!
//! `amplihack agy` registers each hook as
//! `env AMPLIHACK_HOOK_PROTOCOL=agy <amplihack-hooks> <subcommand>`. The
//! events in `fixtures/agy-events-1.6.1.json` are the ones agy 1.6.1 sent to a
//! hook for one shell call and one file write on 2026-12-22, with the folder,
//! the prompt and the ids replaced. The tests feed them to the real hook
//! binary, so a field amplihack reads under another name fails here.
#[path = "../../../tests/support/isolated_hook.rs"]
mod isolated_hook;

use isolated_hook::HookSandbox;
use serde_json::{Value, json};
use std::io::Write;
use std::path::Path;
use std::process::Stdio;

const RECORDED: &str = include_str!("fixtures/agy-events-1.6.1.json");

/// The recorded `event` for `tool`.
fn recorded(event: &str, tool: &str) -> Value {
    let events: Vec<Value> = serde_json::from_str(RECORDED).unwrap();
    events
        .into_iter()
        .find(|e| e["hookEventName"] == event && e["toolCall"]["name"] == tool)
        .unwrap_or_else(|| panic!("no recorded {event} for {tool}"))
}

/// Runs one hook under the agy protocol and returns its answer and stderr.
/// The recorded folder does not exist here, so the event names the sandbox.
fn hook(subcommand: &str, payload: &Value) -> (Value, String) {
    let sandbox = HookSandbox::new();
    let folder = tempfile::tempdir().unwrap();
    let mut payload = payload.clone();
    payload["cwd"] = json!(folder.path());
    hook_in(&sandbox, folder.path(), subcommand, &payload)
}

/// [`hook`] in `sandbox`, with `payload` unchanged and the hook started in
/// `started_in`.
fn hook_in(
    sandbox: &HookSandbox,
    started_in: &Path,
    subcommand: &str,
    payload: &Value,
) -> (Value, String) {
    let mut child = sandbox
        .command(env!("CARGO_BIN_EXE_amplihack-hooks"))
        .current_dir(started_in)
        .arg(subcommand)
        .env("AMPLIHACK_HOOK_PROTOCOL", "agy")
        .env("AMPLIHACK_AGENT_BINARY", "agy")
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
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert_eq!(output.status.code(), Some(0), "{stderr}");
    let answer = serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|e| panic!("stdout is not one JSON object ({e}): {output:?}"));
    (answer, stderr)
}

/// How many stderr lines say that no command was found.
fn unchecked(stderr: &str) -> usize {
    stderr
        .lines()
        .filter(|l| l.contains("found no command"))
        .count()
}

#[test]
fn the_recorded_shell_event_is_checked() {
    let mut event = recorded("PreToolUse", "run_command");
    let (answer, stderr) = hook("pre-tool-use", &event);
    assert_eq!(answer, json!({}), "an ordinary command runs");
    assert_eq!(unchecked(&stderr), 0, "{stderr}");

    event["toolCall"]["args"]["CommandLine"] = json!("git commit --no-verify -m x");
    let (answer, _) = hook("pre-tool-use", &event);
    assert_eq!(answer["decision"], "deny", "{answer}");
    assert!(answer["reason"].is_string(), "{answer}");
}

#[test]
fn a_shell_event_without_its_command_is_reported_once() {
    let mut event = recorded("PreToolUse", "run_command");
    let args = event["toolCall"]["args"].as_object_mut().unwrap();
    let command = args.remove("CommandLine").unwrap();
    args.insert("RenamedLine".to_string(), command);
    let (answer, stderr) = hook("pre-tool-use", &event);
    assert_eq!(answer, json!({}));
    assert_eq!(unchecked(&stderr), 1, "{stderr}");
}

#[test]
fn a_tool_event_that_names_no_tool_is_refused() {
    let mut event = recorded("PreToolUse", "run_command");
    event["toolCall"].as_object_mut().unwrap().remove("name");
    let (answer, _) = hook("pre-tool-use", &event);
    assert_eq!(answer["decision"], "deny", "{answer}");
}

/// agy starts a hook in the `.agents` folder. The hook works in the session's
/// folder, which the event names: it refuses to delete that folder, and
/// leaves nothing beside the hooks file for a recipe to commit.
#[test]
fn a_hook_started_in_the_agents_folder_works_in_the_sessions_folder() {
    let sandbox = HookSandbox::new();
    let session = tempfile::tempdir().unwrap();
    let folder = session.path().canonicalize().unwrap();
    let agents = folder.join(".agents");
    std::fs::create_dir(&agents).unwrap();

    let mut start = recorded("PreToolUse", "run_command");
    start["hookEventName"] = json!("SessionStart");
    start.as_object_mut().unwrap().remove("toolCall");
    start["cwd"] = json!(folder);
    hook_in(&sandbox, &agents, "session-start", &start);
    assert_eq!(std::fs::read_dir(&agents).unwrap().count(), 0);

    let mut delete = recorded("PreToolUse", "run_command");
    delete["cwd"] = json!(folder);
    delete["toolCall"]["args"]["CommandLine"] = json!(format!("rm -rf {}", folder.display()));
    let (answer, _) = hook_in(&sandbox, &agents, "pre-tool-use", &delete);
    assert_eq!(answer["decision"], "deny", "{answer}");
}

#[test]
fn the_other_recorded_events_are_read_without_an_error() {
    let write = recorded("PreToolUse", "write_file");
    assert_eq!(hook("pre-tool-use", &write).0, json!({}));
    let post = recorded("PostToolUse", "run_command");
    assert_eq!(hook("post-tool-use", &post).0, json!({}));
}
