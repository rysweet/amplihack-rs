//! Issue #3819: the Gemini CLI hook payloads and answers.
//!
//! Gemini CLI 0.74.0 (`docs/hooks/reference.md` in its package) names its
//! events after its own loop, sends snake_case fields and reads one JSON
//! object back. `amplihack gemini` registers amplihack's hooks under these
//! events, each with `AMPLIHACK_HOOK_PROTOCOL=gemini`:
//!
//! | Gemini event   | amplihack hook                                   |
//! |----------------|--------------------------------------------------|
//! | `BeforeTool`   | `pre-tool-use`                                   |
//! | `AfterTool`    | `post-tool-use`                                  |
//! | `BeforeAgent`  | `workflow-classification-reminder`, `user-prompt-submit` |
//! | `AfterAgent`   | `stop`                                           |
//! | `SessionStart` | `session-start`                                  |
//! | `SessionEnd`   | `session-stop-event`                             |
//! | `PreCompress`  | `pre-compact`                                    |
//!
//! The payload's event name is mapped to amplihack's own before it is read,
//! and Gemini's built-in tool names to the ones amplihack's checks know.
//! Gemini's session file is not a Claude transcript, so its path is dropped,
//! as for Codex. The answer keeps only the fields Gemini documents for the
//! event; a refusal is `{"decision":"deny","reason":…}`.

use amplihack_types::HookInput;
use serde_json::{Value, json};

/// amplihack's event name for a Gemini event, `None` for an event amplihack
/// does not register.
fn amplihack_event(gemini: &str) -> Option<&'static str> {
    Some(match gemini {
        "BeforeTool" => "PreToolUse",
        "AfterTool" => "PostToolUse",
        "BeforeAgent" => "UserPromptSubmit",
        "AfterAgent" => "Stop",
        "SessionStart" => "SessionStart",
        "SessionEnd" => "SessionEnd",
        "PreCompress" => "PreCompact",
        _ => return None,
    })
}

/// The payload with its event named as amplihack names it. An event
/// amplihack does not register gets a name no hook reads, so it is a
/// no-op. Text that is not a JSON object is returned unchanged.
pub(super) fn rename_event(input_json: &str) -> String {
    let Ok(Value::Object(mut map)) = serde_json::from_str::<Value>(input_json) else {
        return input_json.to_string();
    };
    let Some(event) = map.get("hook_event_name").and_then(Value::as_str) else {
        return input_json.to_string();
    };
    let renamed = amplihack_event(event).unwrap_or("GeminiEventNotRegistered");
    map.insert(
        "hook_event_name".to_string(),
        Value::String(renamed.to_string()),
    );
    Value::Object(map).to_string()
}

/// amplihack's name for a Gemini built-in tool whose arguments amplihack's
/// checks read. Gemini's `run_shell_command`, `write_file`, `replace` and
/// `read_file` take `command` and `file_path` as Claude's tools do.
fn tool_name(gemini: String) -> String {
    match gemini.as_str() {
        "run_shell_command" => "Bash".to_string(),
        "write_file" => "Write".to_string(),
        "replace" => "Edit".to_string(),
        "read_file" => "Read".to_string(),
        _ => gemini,
    }
}

pub(super) fn normalize_gemini_input(input: HookInput) -> HookInput {
    match input {
        HookInput::PreToolUse {
            tool_name: name,
            tool_input,
            session_id,
            cwd,
        } => HookInput::PreToolUse {
            tool_name: tool_name(name),
            tool_input,
            session_id,
            cwd,
        },
        HookInput::PostToolUse {
            tool_name: name,
            tool_input,
            tool_result,
            session_id,
        } => HookInput::PostToolUse {
            tool_name: tool_name(name),
            tool_input,
            tool_result,
            session_id,
        },
        HookInput::Stop {
            stop_hook_active,
            session_id,
            ..
        } => HookInput::Stop {
            stop_hook_active,
            transcript_path: None,
            session_id,
        },
        HookInput::SessionStop {
            session_id, extra, ..
        } => HookInput::SessionStop {
            session_id,
            transcript_path: None,
            extra,
        },
        HookInput::PreCompact {
            session_id, extra, ..
        } => HookInput::PreCompact {
            session_id,
            transcript_path: None,
            extra,
        },
        other => other,
    }
}

/// The reason a refusal or a request to go on gives, from whichever field
/// amplihack's hook filled.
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

/// amplihack's answer for `event` (amplihack's name), with only the fields
/// Gemini documents for it.
pub(super) fn gemini_output(event: &str, output: Value) -> Value {
    let mut out = serde_json::Map::new();
    match event {
        "PreToolUse" | "Stop" if is_refusal(&output) => {
            let reason = reason_of(&output).unwrap_or(match event {
                "Stop" => "Continue working on the current task.",
                _ => "Amplihack security check denied this tool",
            });
            out.insert("decision".to_string(), json!("deny"));
            out.insert("reason".to_string(), json!(reason));
        }
        "PostToolUse" | "UserPromptSubmit" | "SessionStart" => {
            if let Some(context) = output
                .pointer("/hookSpecificOutput/additionalContext")
                .and_then(Value::as_str)
            {
                let gemini_event = match event {
                    "PostToolUse" => "AfterTool",
                    "UserPromptSubmit" => "BeforeAgent",
                    _ => "SessionStart",
                };
                out.insert(
                    "hookSpecificOutput".to_string(),
                    json!({"hookEventName": gemini_event, "additionalContext": context}),
                );
            }
        }
        _ => {}
    }
    if let Some(message) = output.get("systemMessage").and_then(Value::as_str) {
        out.insert("systemMessage".to_string(), json!(message));
    }
    Value::Object(out)
}

/// The refusal sent when the BeforeTool check could not run.
pub(super) fn security_denial() -> Value {
    json!({
        "decision": "deny",
        "reason": "Amplihack security check could not process tool input",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_registered_event_has_an_amplihack_name() {
        for (gemini, ours) in [
            ("BeforeTool", "PreToolUse"),
            ("AfterTool", "PostToolUse"),
            ("BeforeAgent", "UserPromptSubmit"),
            ("AfterAgent", "Stop"),
            ("SessionStart", "SessionStart"),
            ("SessionEnd", "SessionEnd"),
            ("PreCompress", "PreCompact"),
        ] {
            assert_eq!(amplihack_event(gemini), Some(ours));
        }
        assert_eq!(amplihack_event("BeforeModel"), None);
        assert_eq!(amplihack_event("Notification"), None);
    }

    #[test]
    fn rename_keeps_the_other_fields() {
        let out: Value = serde_json::from_str(&rename_event(
            r#"{"hook_event_name":"AfterTool","tool_name":"x","tool_response":{"a":1}}"#,
        ))
        .unwrap();
        assert_eq!(out["hook_event_name"], "PostToolUse");
        assert_eq!(out["tool_response"]["a"], 1);
        assert_eq!(rename_event("not json"), "not json");
    }

    #[test]
    fn shell_and_file_tools_get_the_names_amplihacks_checks_read() {
        let input = normalize_gemini_input(HookInput::PreToolUse {
            tool_name: "run_shell_command".into(),
            tool_input: json!({"command": "ls"}),
            session_id: None,
            cwd: None,
        });
        assert!(matches!(input, HookInput::PreToolUse { tool_name, .. } if tool_name == "Bash"));
        assert_eq!(tool_name("google_web_search".into()), "google_web_search");
    }

    #[test]
    fn a_session_file_is_never_read_as_a_claude_transcript() {
        let input = normalize_gemini_input(HookInput::Stop {
            stop_hook_active: Some(false),
            transcript_path: Some("/g/session.json".into()),
            session_id: Some("s".into()),
        });
        assert!(matches!(
            input,
            HookInput::Stop {
                transcript_path: None,
                ..
            }
        ));
    }

    #[test]
    fn refusals_become_decision_deny_with_the_reason() {
        let pre = gemini_output(
            "PreToolUse",
            json!({"hookSpecificOutput": {"permissionDecision": "deny",
                   "permissionDecisionReason": "no"}, "block": true}),
        );
        assert_eq!(pre, json!({"decision": "deny", "reason": "no"}));
        let stop = gemini_output("Stop", json!({"decision": "block", "reason": "go on"}));
        assert_eq!(stop, json!({"decision": "deny", "reason": "go on"}));
        assert_eq!(
            gemini_output("Stop", json!({"decision": "approve"})),
            json!({})
        );
    }

    #[test]
    fn context_goes_where_gemini_reads_it() {
        let out = gemini_output(
            "UserPromptSubmit",
            json!({"additionalContext": "c",
                   "hookSpecificOutput": {"hookEventName": "UserPromptSubmit", "additionalContext": "c"}}),
        );
        assert_eq!(
            out,
            json!({"hookSpecificOutput": {"hookEventName": "BeforeAgent", "additionalContext": "c"}})
        );
        assert_eq!(
            gemini_output("PreCompact", json!({"systemMessage": "m"})),
            json!({"systemMessage": "m"})
        );
        assert_eq!(gemini_output("SessionEnd", json!({"x": 1})), json!({}));
    }
}
