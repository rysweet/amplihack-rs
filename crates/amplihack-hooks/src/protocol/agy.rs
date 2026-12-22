//! Issue #3827: the Antigravity CLI (`agy`) hook payloads and answers.
//!
//! Source: <https://antigravity.google/docs/hooks.md>, checked against
//! agy 1.6.1 (PR #4014, comment 7924180581). agy uses Claude's event names
//! for the four events amplihack registers, but sends camelCase fields and
//! puts the tool under `toolCall` (`{"id", "name", "args"}`). `amplihack agy`
//! registers amplihack's hooks with `AMPLIHACK_HOOK_PROTOCOL=agy`:
//!
//! | agy event      | amplihack hook   |
//! |----------------|------------------|
//! | `SessionStart` | `session-start`  |
//! | `PreToolUse`   | `pre-tool-use`   |
//! | `PostToolUse`  | `post-tool-use`  |
//! | `Stop`         | `stop`           |
//!
//! `PreInvocation` and `PostInvocation` fire around every model call, not
//! once per user prompt, so amplihack registers nothing for them and reads
//! them as no-ops.
//!
//! The payload is rewritten into the fields amplihack's checks read before
//! it is parsed: `toolCall.name` and `toolCall.args` become `tool_name` and
//! `tool_input`, `result` becomes `tool_result`, `conversationId` becomes
//! `session_id` and `continuationActive` becomes `stop_hook_active`. agy's
//! transcript is not a Claude transcript, so its path is dropped. The four
//! built-in tools whose arguments amplihack checks get Claude's names and
//! argument keys as well as their own.
//!
//! The answer keeps only what the page documents: a refusal is
//! `{"decision":"deny","reason":…}`, a Stop that keeps working is
//! `{"decision":"continue","reason":…}`, SessionStart context is an
//! `injectSteps` system message, and PostToolUse context (which includes
//! operator guidance for a running step) is appended to the tool result
//! through `overwriteResult`, the only PostToolUse field agy reads.
//!
//! agy starts a hook in the folder holding its hooks file, so the hook moves
//! to the event's `cwd` first.
//!
//! agy fails open when a hook exits non-zero, so a PreToolUse check that
//! cannot run answers with a JSON refusal on exit 0.

use serde_json::{Map, Value, json};

/// The events amplihack registers with agy.
const REGISTERED: &[&str] = &["SessionStart", "PreToolUse", "PostToolUse", "Stop"];

/// Claude's name and argument keys for an agy built-in tool whose arguments
/// amplihack's checks read.
fn claude_tool(agy: &str) -> Option<(&'static str, &'static [(&'static str, &'static str)])> {
    Some(match agy {
        "run_command" => ("Bash", &[("CommandLine", "command")]),
        "write_file" => ("Write", &[("Path", "file_path"), ("Content", "content")]),
        "edit_file" => (
            "Edit",
            &[
                ("Path", "file_path"),
                ("Target", "old_string"),
                ("Replacement", "new_string"),
            ],
        ),
        "read_file" => ("Read", &[("Path", "file_path")]),
        _ => return None,
    })
}

/// Makes the event's `cwd`, the folder agy runs the session's commands in,
/// this process's working directory. agy 1.6.1 starts a hook in the `.agents`
/// folder its hooks file is in.
pub(super) fn enter_session_folder(input_json: &str) {
    let folder = serde_json::from_str::<Value>(input_json)
        .ok()
        .and_then(|event| event.get("cwd")?.as_str().map(std::path::PathBuf::from))
        .filter(|folder| folder.is_absolute());
    if let Some(folder) = folder
        && let Err(error) = std::env::set_current_dir(&folder)
    {
        eprintln!(
            "amplihack: warning: cannot enter {}, the folder agy names: {error}",
            folder.display()
        );
    }
}

/// The payload in the fields amplihack reads. An event amplihack does not
/// register gets a name no hook reads, so it is a no-op. Text that is not a
/// JSON object is returned unchanged.
pub(super) fn normalize_payload(input_json: &str) -> String {
    let Ok(Value::Object(mut map)) = serde_json::from_str::<Value>(input_json) else {
        return input_json.to_string();
    };
    let event = map
        .get("hookEventName")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let event = if REGISTERED.contains(&event) {
        event.to_string()
    } else {
        "AgyEventNotRegistered".to_string()
    };
    map.remove("hookEventName");
    map.insert("hook_event_name".to_string(), Value::String(event));
    map.remove("transcriptPath");
    if let Some(id) = map.remove("conversationId") {
        map.insert("session_id".to_string(), id);
    }
    if let Some(active) = map.remove("continuationActive") {
        map.insert("stop_hook_active".to_string(), active);
    }
    if let Some(result) = map.remove("result") {
        map.insert("tool_result".to_string(), result);
    }
    if let Some(Value::Object(call)) = map.remove("toolCall") {
        let name = call
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let mut args = match call.get("args") {
            Some(Value::Object(args)) => args.clone(),
            _ => Map::new(),
        };
        let name = match claude_tool(&name) {
            Some((claude, keys)) => {
                for (from, to) in keys {
                    if let Some(value) = args.get(*from).cloned() {
                        args.entry(to.to_string()).or_insert(value);
                    }
                }
                claude.to_string()
            }
            None => name,
        };
        // A call with no name cannot be checked. Without `tool_name` the
        // payload does not parse, and the check answers with a refusal.
        if !name.is_empty() {
            map.insert("tool_name".to_string(), Value::String(name));
        }
        map.insert("tool_input".to_string(), Value::Object(args));
    }
    Value::Object(map).to_string()
}

/// The tool's text output from a PostToolUse payload, kept so that added
/// context can follow it in `overwriteResult`.
pub(super) fn tool_result(input_json: &str) -> Option<String> {
    let value: Value = serde_json::from_str(input_json).ok()?;
    if value.get("hookEventName").and_then(Value::as_str) != Some("PostToolUse") {
        return None;
    }
    Some(
        value
            .get("result")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
    )
}

fn reason_of(output: &Value) -> Option<&str> {
    [
        "/hookSpecificOutput/permissionDecisionReason",
        "/reason",
        "/message",
        "/permissionDecisionReason",
    ]
    .iter()
    .find_map(|pointer| output.pointer(pointer).and_then(Value::as_str))
}

fn is_refusal(output: &Value) -> bool {
    output
        .pointer("/hookSpecificOutput/permissionDecision")
        .and_then(Value::as_str)
        == Some("deny")
        || output.get("permissionDecision").and_then(Value::as_str) == Some("deny")
        || output.get("block").and_then(Value::as_bool) == Some(true)
        || output.get("decision").and_then(Value::as_str) == Some("block")
}

fn context_of(output: &Value) -> Option<&str> {
    output
        .pointer("/hookSpecificOutput/additionalContext")
        .and_then(Value::as_str)
        .filter(|text| !text.trim().is_empty())
}

/// amplihack's answer for `event`, in the fields agy documents for it.
/// `result` is the tool's output for a PostToolUse event.
pub(super) fn agy_output(event: &str, output: Value, result: Option<&str>) -> Value {
    let mut out = Map::new();
    match event {
        "PreToolUse" if is_refusal(&output) => {
            let reason = reason_of(&output).unwrap_or("Amplihack security check denied this tool");
            out.insert("decision".to_string(), json!("deny"));
            out.insert("reason".to_string(), json!(reason));
        }
        "Stop" if is_refusal(&output) => {
            let reason = reason_of(&output).unwrap_or("Continue working on the current task.");
            out.insert("decision".to_string(), json!("continue"));
            out.insert("reason".to_string(), json!(reason));
        }
        "SessionStart" => {
            if let Some(context) = context_of(&output) {
                out.insert(
                    "injectSteps".to_string(),
                    json!([{"systemMessage": {"systemMessage": context}}]),
                );
            }
        }
        "PostToolUse" => {
            if let Some(context) = context_of(&output) {
                let text = match result.unwrap_or_default() {
                    "" => context.to_string(),
                    result => format!("{result}\n\n{context}"),
                };
                out.insert("overwriteResult".to_string(), json!(text));
            }
        }
        _ => {}
    }
    Value::Object(out)
}

/// The refusal sent when the PreToolUse check could not run.
pub(super) fn security_denial() -> Value {
    json!({
        "decision": "deny",
        "reason": "Amplihack security check could not process tool input",
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use amplihack_types::HookInput;

    fn parsed(payload: Value) -> HookInput {
        serde_json::from_str(&normalize_payload(&payload.to_string())).unwrap()
    }

    #[test]
    fn a_shell_call_reads_as_bash_with_its_command() {
        let input = parsed(json!({
            "hookEventName": "PreToolUse", "conversationId": "c1", "cwd": "/w",
            "transcriptPath": "/t", "stepIdx": 0,
            "toolCall": {"id": "1", "name": "run_command",
                         "args": {"CommandLine": "git push --force", "WaitMsBeforeAsync": 0}}
        }));
        match input {
            HookInput::PreToolUse {
                tool_name,
                tool_input,
                session_id,
                cwd,
            } => {
                assert_eq!(tool_name, "Bash");
                assert_eq!(tool_input["command"], "git push --force");
                assert_eq!(tool_input["CommandLine"], "git push --force");
                assert_eq!(session_id.as_deref(), Some("c1"));
                assert_eq!(cwd.as_deref(), Some(std::path::Path::new("/w")));
            }
            other => panic!("expected PreToolUse, got {other:?}"),
        }
    }

    #[test]
    fn file_tools_get_claudes_names_and_keys() {
        for (agy, claude, args, key, want) in [
            (
                "write_file",
                "Write",
                json!({"Path": "/a", "Content": "x"}),
                "file_path",
                "/a",
            ),
            (
                "edit_file",
                "Edit",
                json!({"Path": "/b", "Target": "o", "Replacement": "n"}),
                "old_string",
                "o",
            ),
            (
                "read_file",
                "Read",
                json!({"Path": "/c"}),
                "file_path",
                "/c",
            ),
        ] {
            let input = parsed(json!({"hookEventName": "PreToolUse",
                "toolCall": {"id": "1", "name": agy, "args": args}}));
            match input {
                HookInput::PreToolUse {
                    tool_name,
                    tool_input,
                    ..
                } => {
                    assert_eq!(tool_name, claude);
                    assert_eq!(tool_input[key], want);
                }
                other => panic!("expected PreToolUse, got {other:?}"),
            }
        }
        let input = parsed(json!({"hookEventName": "PreToolUse",
            "toolCall": {"id": "1", "name": "search_web", "args": {"query": "q"}}}));
        assert!(
            matches!(input, HookInput::PreToolUse { tool_name, .. } if tool_name == "search_web")
        );
    }

    #[test]
    fn post_tool_use_keeps_the_result_and_stop_reads_the_loop_guard() {
        let input = parsed(
            json!({"hookEventName": "PostToolUse", "result": "out", "error": "",
            "toolCall": {"id": "1", "name": "read_file", "args": {"Path": "/c"}}}),
        );
        assert!(matches!(input,
            HookInput::PostToolUse { tool_result: Some(Value::String(r)), .. } if r == "out"));
        let input = parsed(json!({"hookEventName": "Stop", "continuationActive": true,
            "transcriptPath": "/t", "fullyIdle": true, "conversationId": "c"}));
        match input {
            HookInput::Stop {
                stop_hook_active,
                transcript_path,
                session_id,
            } => {
                assert_eq!(stop_hook_active, Some(true));
                assert_eq!(transcript_path, None);
                assert_eq!(session_id.as_deref(), Some("c"));
            }
            other => panic!("expected Stop, got {other:?}"),
        }
    }

    #[test]
    fn unregistered_events_are_no_ops() {
        for event in ["PreInvocation", "PostInvocation", "Elsewhere"] {
            assert!(matches!(
                parsed(json!({"hookEventName": event, "conversationId": "c"})),
                HookInput::Unknown
            ));
        }
        assert_eq!(normalize_payload("not json"), "not json");
    }

    #[test]
    fn refusals_take_agys_documented_shapes() {
        let pre = agy_output(
            "PreToolUse",
            json!({"hookSpecificOutput": {"permissionDecision": "deny",
                   "permissionDecisionReason": "no"}, "block": true}),
            None,
        );
        assert_eq!(pre, json!({"decision": "deny", "reason": "no"}));
        let stop = agy_output(
            "Stop",
            json!({"decision": "block", "reason": "go on"}),
            None,
        );
        assert_eq!(stop, json!({"decision": "continue", "reason": "go on"}));
        assert_eq!(
            agy_output("Stop", json!({"decision": "approve"}), None),
            json!({})
        );
        assert_eq!(agy_output("PreToolUse", json!({}), None), json!({}));
        assert_eq!(security_denial()["decision"], "deny");
    }

    #[test]
    fn context_goes_where_agy_reads_it() {
        let start = agy_output(
            "SessionStart",
            json!({"hookSpecificOutput": {"hookEventName": "SessionStart", "additionalContext": "c"}}),
            None,
        );
        assert_eq!(
            start,
            json!({"injectSteps": [{"systemMessage": {"systemMessage": "c"}}]})
        );
        let post = agy_output(
            "PostToolUse",
            json!({"hookSpecificOutput": {"additionalContext": "guidance"}}),
            Some("out"),
        );
        assert_eq!(post, json!({"overwriteResult": "out\n\nguidance"}));
        assert_eq!(
            agy_output("PostToolUse", json!({"systemMessage": "m"}), Some("out")),
            json!({})
        );
    }

    #[test]
    fn the_result_is_read_only_from_post_tool_use() {
        assert_eq!(
            tool_result(r#"{"hookEventName":"PostToolUse","result":"r"}"#).as_deref(),
            Some("r")
        );
        assert_eq!(tool_result(r#"{"hookEventName":"PreToolUse"}"#), None);
    }
}
