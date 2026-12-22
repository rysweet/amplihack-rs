//! Hook protocol: run_hook(), panic handler, SIGPIPE handling.
//!
//! Every hook binary uses `run_hook()` as the entry point. It handles:
//! - JSON stdin reading
//! - Panic recovery (catch_unwind → `b"{}"`)
//! - SIGPIPE handling (graceful pipe closure)
//! - Telemetry (stderr JSON line per invocation)

mod agy;
mod codex;
mod gemini;
use crate::hook_text::{self, Action, ModelText};
use codex::{codex_output, normalize_codex_input};
use gemini::{gemini_output, normalize_gemini_input};

use amplihack_types::HookInput;
use anyhow::Context;
use serde::Serialize;
use std::io::{self, Read, Write};
use std::panic::AssertUnwindSafe;
use std::time::Instant;

/// Failure policy for a hook.
///
/// Determines what happens when a hook encounters an error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailurePolicy {
    /// On error, output `{}` and exit 0 (don't break the user).
    Open,
    /// On error, output error JSON and exit non-zero (reject on error).
    Closed,
}

/// Trait that all hooks implement.
pub trait Hook {
    /// Process the hook input and return the output as a JSON value.
    fn process(&self, input: HookInput) -> anyhow::Result<serde_json::Value>;

    /// The hook name (for telemetry and logging).
    fn name(&self) -> &'static str;

    /// The failure policy for this hook.
    fn failure_policy(&self) -> FailurePolicy {
        FailurePolicy::Open
    }

    /// The context category controlled by the hook-text setting.
    /// Hooks without a declaration keep their existing behaviour.
    fn model_text(&self) -> Option<ModelText> {
        None
    }

    /// Canonical `hook_event_name` this hook handles (e.g. `"SessionStart"`).
    ///
    /// The multicall binary dispatches by subcommand, so the event is known
    /// from argv even when the host omits it from the payload. Some hosts
    /// (notably GitHub Copilot CLI) send SessionStart/UserPromptSubmit/Stop
    /// payloads with **no** `hook_event_name`/`hookEventName` field. Without
    /// this, such payloads deserialize to [`HookInput::Unknown`] and the hook
    /// silently no-ops. When this returns `Some(_)`, `run_hook` injects the
    /// event name into an event-less object payload before deserializing, so
    /// dispatch is deterministic regardless of host. Returns `None` for hooks
    /// that should rely solely on payload-based detection.
    fn hook_event_name(&self) -> Option<&'static str> {
        None
    }
}

/// Run a hook with full protocol handling.
///
/// This is the main entry point for hook binaries. It:
/// 1. Suppresses panic output to stderr
/// 2. Reads JSON from stdin
/// 3. Calls `hook.process(input)`
/// 4. Writes JSON to stdout
/// 5. On any failure (including panics): outputs `{}` (fail-open) or error (fail-closed)
/// 6. Emits telemetry to stderr
pub fn run_hook<H: Hook>(hook: H) {
    let start = Instant::now();
    let hook_name = hook.name();
    let policy = hook.failure_policy();
    // Hook wire protocol belongs to the host invoking this hook. The active
    // agent binary can be inherited by nested Claude/Copilot processes, so it
    // must not select the hook protocol.
    let protocol = HostProtocol::from_env();
    let codex = protocol == HostProtocol::Codex;
    let gemini = protocol == HostProtocol::Gemini;
    // Issue #3827: the Antigravity CLI (agy).
    let agy = protocol == HostProtocol::Agy;
    // Codex, Gemini and agy each read a native answer shape, not Claude's.
    let native = codex || gemini || agy;
    // Issue #3819: under a native protocol a BeforeTool/PreToolUse check that
    // cannot run refuses the tool instead of letting it through.
    let security = native && hook_name == "pre_tool_use";
    let text_action = hook.model_text().map(|category| {
        let parsed = hook_text::from_env();
        if let Some(record) = parsed.record {
            // A diagnostic must not change a hook's output or failure policy.
            let _ = writeln!(io::stderr(), "{record}");
        }
        hook_text::action(parsed.setting, category)
    });

    let result = std::panic::catch_unwind(AssertUnwindSafe(|| -> anyhow::Result<()> {
        let input_json = read_stdin(native)?;
        // agy starts a hook in the folder holding its hooks file, not in the
        // session's, which amplihack's checks and state files are about.
        if agy {
            agy::enter_session_folder(&input_json);
        }
        // Issue #3827: agy's tool output, which added context follows.
        let agy_result = if agy {
            agy::tool_result(&input_json)
        } else {
            None
        };
        // Issue #3819: Gemini names its events after its own loop.
        let input_json = if gemini {
            gemini::rename_event(&input_json)
        } else if agy {
            agy::normalize_payload(&input_json)
        } else {
            input_json
        };

        let input: HookInput = deserialize_hook_input(
            &input_json,
            if security {
                Some("PreToolUse")
            } else {
                hook.hook_event_name()
            },
        )
        .context("failed to deserialize hook input JSON")?;

        anyhow::ensure!(
            !security || matches!(&input, HookInput::PreToolUse { .. }),
            "invalid Codex tool security event"
        );
        let event = match &input {
            HookInput::PreToolUse { .. } => "PreToolUse",
            HookInput::PostToolUse { .. } => "PostToolUse",
            HookInput::Stop { .. } => "Stop",
            HookInput::SessionStart { .. } => "SessionStart",
            HookInput::SessionStop { .. } => "SessionEnd",
            HookInput::UserPromptSubmit { .. } => "UserPromptSubmit",
            _ => "",
        };
        // Codex transcripts are not Claude transcripts. Do not feed them into
        // transcript-driven Stop/power-steering checks or synthesize continuation.
        if codex && matches!(event, "Stop") {
            write_stdout(b"{}")?;
            return Ok(());
        }
        let input = if codex {
            normalize_codex_input(input)
        } else if gemini {
            normalize_gemini_input(input)
        } else {
            input
        };
        // Unknown events are a native no-op.
        if matches!(input, HookInput::Unknown) {
            write_stdout(if native { b"{}" } else { br#"{"version":1}"# })?;
            return Ok(());
        }

        let output = if text_action == Some(Action::Approve) {
            None
        } else {
            let output = hook.process(input)?;
            Some(if text_action == Some(Action::StripContext) {
                hook_text::strip_model_text(output)
            } else {
                output
            })
        };
        // Issue #3435: operator guidance appended while this agent step runs.
        // Asked for only after the hook's own work succeeded, since what is
        // printed is recorded as given to the step. It is not hook text, so
        // the hook-text setting does not remove it.
        let guidance = if security {
            None
        } else {
            crate::run_guidance::new_guidance(event)
        };
        let output = match (output, guidance) {
            (None, None) if gemini || agy => serde_json::json!({}),
            (None, None) => {
                write_stdout(hook_text::APPROVE.as_bytes())?;
                return Ok(());
            }
            (None, Some(block)) => crate::run_guidance::merge_context(
                event,
                serde_json::from_str(hook_text::APPROVE)?,
                &block,
            ),
            (Some(output), Some(block)) => {
                crate::run_guidance::merge_context(event, output, &block)
            }
            (Some(output), None) => output,
        };
        let output = if codex {
            codex_output(event, output)
        } else if gemini {
            gemini_output(event, output)
        } else if agy {
            agy::agy_output(event, output, agy_result.as_deref())
        } else {
            output
        };
        let output_bytes = serde_json::to_vec(&output)?;
        if security {
            codex::write_security_response(&output_bytes)?;
        } else {
            write_stdout(&output_bytes)?;
        }
        Ok(())
    }));

    let duration = start.elapsed();

    match result {
        Ok(Ok(())) => {
            emit_telemetry(hook_name, duration, "ok", None);
        }
        Ok(Err(e)) => {
            let message = if security {
                "security hook failed".to_string()
            } else {
                e.to_string()
            };
            emit_telemetry(hook_name, duration, "error", Some(&message));
            if security {
                codex::deny_on_failure(&protocol.security_denial());
                return;
            }
            match policy {
                FailurePolicy::Open => {
                    if write_stdout(b"{}").is_err() {
                        std::process::exit(3);
                    }
                }
                FailurePolicy::Closed => {
                    let error_output = serde_json::json!({
                        "error": e.to_string()
                    });
                    let _ = write_stdout(
                        serde_json::to_string(&error_output)
                            .unwrap_or_else(|_| "{}".to_string())
                            .as_bytes(),
                    );
                    std::process::exit(2);
                }
            }
        }
        Err(_panic) => {
            emit_telemetry(hook_name, duration, "panic", Some("hook panicked"));
            if security {
                codex::deny_on_failure(&protocol.security_denial());
                return;
            }
            // Intentional: on panic, write best-effort empty JSON response.
            // If stdout is broken too, there's nothing more we can do.
            let _ = io::stdout().write_all(b"{}\n");
            let _ = io::stdout().flush();
        }
    }
}

#[cfg(test)]
pub(crate) fn codex_hook_protocol_selected() -> bool {
    HostProtocol::from_env() == HostProtocol::Codex
}

/// The wire protocol of the host that runs this hook, chosen only by the
/// exact value of `AMPLIHACK_HOOK_PROTOCOL`, which the hook command itself
/// sets. The agent binary is inherited and never selects it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HostProtocol {
    /// Claude Code and GitHub Copilot CLI: `{"version":1}` and friends.
    Default,
    Codex,
    /// Issue #3819: Gemini CLI.
    Gemini,
    /// Issue #3827: Antigravity CLI (`agy`).
    Agy,
}

impl HostProtocol {
    pub(crate) fn from_env() -> Self {
        match std::env::var("AMPLIHACK_HOOK_PROTOCOL").as_deref() {
            Ok("codex") => Self::Codex,
            Ok("gemini") => Self::Gemini,
            Ok("agy") => Self::Agy,
            _ => Self::Default,
        }
    }

    fn security_denial(self) -> serde_json::Value {
        match self {
            Self::Gemini => gemini::security_denial(),
            Self::Agy => agy::security_denial(),
            _ => codex::security_denial(),
        }
    }
}

/// Deserialize the hook payload, injecting a known `hook_event_name` when the
/// host omitted it.
///
/// GitHub Copilot CLI sends SessionStart/UserPromptSubmit/Stop payloads without
/// any `hook_event_name`/`hookEventName` field. Since the multicall binary
/// dispatched to a specific hook (via subcommand), we know the intended event
/// and inject it into an event-less JSON object so the payload deserializes to
/// the right [`HookInput`] variant instead of [`HookInput::Unknown`]. Payloads
/// that already carry an event field, non-object payloads, and hooks that
/// return `None` from [`Hook::hook_event_name`] are passed through unchanged.
fn deserialize_hook_input(
    input_json: &str,
    known_event: Option<&str>,
) -> anyhow::Result<HookInput> {
    if let Some(event) = known_event
        && let Ok(serde_json::Value::Object(mut map)) =
            serde_json::from_str::<serde_json::Value>(input_json)
    {
        let has_event = map.contains_key("hook_event_name") || map.contains_key("hookEventName");
        if !has_event {
            map.insert(
                "hook_event_name".to_string(),
                serde_json::Value::String(event.to_string()),
            );
            return Ok(serde_json::from_value(serde_json::Value::Object(map))?);
        }
    }
    Ok(serde_json::from_str(input_json)?)
}

fn read_stdin(codex: bool) -> anyhow::Result<String> {
    let mut input = String::new();
    if codex {
        io::stdin()
            .take(4 * 1024 * 1024 + 1)
            .read_to_string(&mut input)?;
        anyhow::ensure!(
            input.len() <= 4 * 1024 * 1024,
            "hook input exceeds 4 MiB limit"
        );
    } else {
        io::stdin().read_to_string(&mut input)?;
    }
    Ok(input)
}

/// Write bytes to stdout, handling SIGPIPE gracefully.
fn write_stdout(data: &[u8]) -> anyhow::Result<()> {
    let stdout = io::stdout();
    let mut handle = stdout.lock();
    match handle.write_all(data) {
        Ok(()) => {}
        Err(e) if is_broken_pipe(&e) => return Ok(()), // graceful pipe closure
        Err(e) => return Err(e.into()),
    }
    match handle.write_all(b"\n") {
        Ok(()) => {}
        Err(e) if is_broken_pipe(&e) => return Ok(()),
        Err(e) => return Err(e.into()),
    }
    match handle.flush() {
        Ok(()) => {}
        Err(e) if is_broken_pipe(&e) => return Ok(()),
        Err(e) => return Err(e.into()),
    }
    Ok(())
}

/// Check if an error is a broken pipe (EPIPE / SIGPIPE).
fn is_broken_pipe(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::BrokenPipe || e.raw_os_error() == Some(32) // EPIPE
}

/// Emit telemetry as a single JSON line to stderr.
#[derive(Serialize)]
struct TelemetryEvent<'a> {
    hook: &'a str,
    duration_us: u128,
    result: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<&'a str>,
}

fn emit_telemetry(hook: &str, duration: std::time::Duration, result: &str, error: Option<&str>) {
    let event = TelemetryEvent {
        hook,
        duration_us: duration.as_micros(),
        result,
        error,
    };
    if let Ok(json) = serde_json::to_string(&event) {
        // Intentional: telemetry is best-effort; stderr failures are not fatal.
        let _ = io::stderr().write_all(json.as_bytes());
        let _ = io::stderr().write_all(b"\n");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestHook;
    impl Hook for TestHook {
        fn process(&self, _input: HookInput) -> anyhow::Result<serde_json::Value> {
            Ok(serde_json::json!({}))
        }
        fn name(&self) -> &'static str {
            "test"
        }
    }

    #[test]
    fn broken_pipe_detection() {
        let e = io::Error::from_raw_os_error(32);
        assert!(is_broken_pipe(&e));
    }

    #[test]
    fn test_hook_default_policy() {
        let hook = TestHook;
        assert_eq!(hook.failure_policy(), FailurePolicy::Open);
    }

    #[test]
    fn injects_event_name_for_eventless_copilot_session_start() {
        // Real Copilot CLI SessionStart payload shape: no hook_event_name.
        let payload = r#"{"sessionId":"abc-123","cwd":"/tmp","source":"new","initialPrompt":"hi"}"#;
        let input = deserialize_hook_input(payload, Some("SessionStart")).unwrap();
        match input {
            HookInput::SessionStart { session_id, .. } => {
                assert_eq!(session_id.as_deref(), Some("abc-123"));
            }
            other => panic!("expected SessionStart, got {other:?}"),
        }
    }

    #[test]
    fn does_not_override_present_event_name() {
        let payload = r#"{"hook_event_name":"Stop","session_id":"z"}"#;
        let input = deserialize_hook_input(payload, Some("SessionStart")).unwrap();
        assert!(matches!(input, HookInput::Stop { .. }));
    }

    #[test]
    fn eventless_payload_without_known_event_stays_unknown() {
        let payload = r#"{"sessionId":"abc-123","source":"new"}"#;
        let input = deserialize_hook_input(payload, None).unwrap();
        assert!(matches!(input, HookInput::Unknown));
    }
}

#[cfg(test)]
mod codex_payload_contract_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn inherited_codex_agent_binary_does_not_select_hook_protocol() {
        let _lock = crate::test_support::env_lock()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let _agent = crate::test_support::EnvVarGuard::set("AMPLIHACK_AGENT_BINARY", "codex");
        let _host = crate::test_support::EnvVarGuard::unset("AMPLIHACK_HOOK_PROTOCOL");
        assert!(!codex_hook_protocol_selected());
        let _codex_host = crate::test_support::EnvVarGuard::set("AMPLIHACK_HOOK_PROTOCOL", "codex");
        assert!(codex_hook_protocol_selected());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn security_denial_subprocess_worker() {
        struct PanickingSecurityHook;
        impl Hook for PanickingSecurityHook {
            fn name(&self) -> &'static str {
                "pre_tool_use"
            }
            fn process(&self, _: HookInput) -> anyhow::Result<serde_json::Value> {
                match std::env::var("AMPLIHACK_TEST_SECURITY_MODE").as_deref() {
                    Ok("allow") => Ok(serde_json::json!({})),
                    Ok("deny") => Ok(serde_json::json!({"block":true})),
                    Ok("error") => anyhow::bail!("controlled security error"),
                    _ => panic!("controlled security hook panic"),
                }
            }
            fn hook_event_name(&self) -> Option<&'static str> {
                Some("PreToolUse")
            }
        }
        if std::env::var_os("AMPLIHACK_TEST_DENIAL_PANIC").is_some() {
            // Redirect only after libtest's startup output. Redirecting the
            // whole harness makes libtest panic before the hook is reached.
            use std::os::fd::AsRawFd;
            let full =
                if std::env::var("AMPLIHACK_TEST_SECURITY_TRANSPORT").as_deref() == Ok("pipe") {
                    let mut fds = [0; 2];
                    assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
                    unsafe {
                        libc::close(fds[0]);
                    }
                    use std::os::fd::FromRawFd;
                    unsafe { std::fs::File::from_raw_fd(fds[1]) }
                } else {
                    std::fs::OpenOptions::new()
                        .write(true)
                        .open("/dev/full")
                        .unwrap()
                };
            assert!(unsafe { libc::dup2(full.as_raw_fd(), libc::STDOUT_FILENO) } >= 0);
            run_hook(PanickingSecurityHook);
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn security_panic_denial_write_failure_is_visible() {
        use std::process::{Command, Stdio};
        for transport in ["full", "pipe"] {
            for mode in ["allow", "deny", "error", "panic"] {
                let mut child = Command::new(std::env::current_exe().unwrap())
                    .args([
                        "--exact",
                        "protocol::codex_payload_contract_tests::security_denial_subprocess_worker",
                        "--nocapture",
                    ])
                    .env("AMPLIHACK_TEST_DENIAL_PANIC", "1")
                    .env("AMPLIHACK_TEST_SECURITY_MODE", mode)
                    .env("AMPLIHACK_TEST_SECURITY_TRANSPORT", transport)
                    .env("AMPLIHACK_HOOK_PROTOCOL", "codex")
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
                        br#"{"hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{}}"#,
                    )
                    .unwrap();
                let output = child.wait_with_output().unwrap();
                assert_eq!(output.status.code(), Some(2));
                assert!(String::from_utf8_lossy(&output.stderr).contains(
                    "Amplihack security response delivery failed; tool execution blocked"
                ));
            }
        }
    }

    #[test]
    fn codex_post_tool_response_reaches_shared_behavior() {
        let input = deserialize_hook_input(
            &json!({
                "hook_event_name":"PostToolUse", "session_id":"codex-session",
                "cwd":"/d0/work", "transcript_path":null,
                "tool_name":"shell_command", "tool_use_id":"tool-1",
                "tool_input":{"command":"pwd"}, "tool_response":{"exit_code":0,"output":"/d0/work"}
            })
            .to_string(),
            Some("PostToolUse"),
        )
        .unwrap();
        match input {
            HookInput::PostToolUse {
                tool_result,
                session_id,
                ..
            } => {
                assert_eq!(session_id.as_deref(), Some("codex-session"));
                assert_eq!(
                    tool_result,
                    Some(json!({"exit_code":0,"output":"/d0/work"}))
                );
            }
            other => panic!("wrong normalized event: {other:?}"),
        }
    }
    /// PreCompact has no event name of its own here, so Codex gets `{}` for
    /// both its success output and its `systemMessage` error output.
    #[test]
    fn codex_pre_compact_output_is_empty() {
        for output in [
            serde_json::json!({}),
            serde_json::json!({"systemMessage": "export failed"}),
        ] {
            assert_eq!(codex_output("PreCompact", output), serde_json::json!({}));
        }
    }

    #[test]
    fn codex_null_transcript_stop_and_session_end_remain_distinct() {
        let stop = deserialize_hook_input(
            r#"{"hook_event_name":"Stop","stop_hook_active":true,"transcript_path":null}"#,
            Some("Stop"),
        )
        .unwrap();
        assert!(matches!(
            stop,
            HookInput::Stop {
                stop_hook_active: Some(true),
                transcript_path: None,
                ..
            }
        ));
        let end = deserialize_hook_input(
            r#"{"hook_event_name":"SessionEnd","reason":"exit","transcript_path":null}"#,
            Some("SessionEnd"),
        )
        .unwrap();
        assert!(matches!(
            end,
            HookInput::SessionStop {
                transcript_path: None,
                ..
            }
        ));
    }
}

#[cfg(test)]
mod codex_selector_exactness_tests {
    use super::*;

    #[test]
    fn only_exact_codex_value_selects_codex_protocol() {
        let _lock = crate::test_support::env_lock()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for value in [
            "codex ", "Codex", "CODEX", "1", "true", "claude", "copilot", "",
        ] {
            let _guard = crate::test_support::EnvVarGuard::set("AMPLIHACK_HOOK_PROTOCOL", value);
            assert!(
                !codex_hook_protocol_selected(),
                "{value:?} must not select codex"
            );
        }
        let _guard = crate::test_support::EnvVarGuard::set("AMPLIHACK_HOOK_PROTOCOL", "codex");
        assert!(codex_hook_protocol_selected());
    }
}

/// Issue #3827: the agy protocol end to end, through `run_hook` in a child
/// process with `AMPLIHACK_HOOK_PROTOCOL=agy` and agy's own payloads.
#[cfg(all(test, target_os = "linux"))]
mod agy_protocol_tests {
    use super::*;
    use serde_json::{Value, json};
    use std::process::{Command, Stdio};

    struct EchoHook;
    impl Hook for EchoHook {
        fn name(&self) -> &'static str {
            match std::env::var("AMPLIHACK_TEST_AGY_EVENT").as_deref() {
                Ok("PreToolUse") => "pre_tool_use",
                _ => "echo",
            }
        }
        fn process(&self, input: HookInput) -> anyhow::Result<Value> {
            Ok(match input {
                HookInput::PreToolUse {
                    tool_name,
                    tool_input,
                    ..
                } => {
                    let command = tool_input["command"].as_str().unwrap_or_default();
                    if tool_name == "Bash" && command.contains("--force") {
                        json!({"hookSpecificOutput": {"hookEventName": "PreToolUse",
                            "permissionDecision": "deny",
                            "permissionDecisionReason": format!("refused: {command}")}})
                    } else {
                        json!({})
                    }
                }
                HookInput::PostToolUse { tool_name, .. } => json!({"hookSpecificOutput": {
                    "hookEventName": "PostToolUse", "additionalContext": format!("saw {tool_name}")}}),
                HookInput::SessionStart { session_id, .. } => json!({"hookSpecificOutput": {
                    "hookEventName": "SessionStart",
                    "additionalContext": format!("session {}", session_id.unwrap_or_default())}}),
                HookInput::Stop {
                    stop_hook_active, ..
                } => {
                    if stop_hook_active == Some(true) {
                        json!({"decision": "approve"})
                    } else {
                        json!({"decision": "block", "reason": "keep going"})
                    }
                }
                other => anyhow::bail!("unexpected input {other:?}"),
            })
        }
    }

    #[test]
    fn agy_worker() {
        if std::env::var_os("AMPLIHACK_TEST_AGY_WORKER").is_some() {
            run_hook(EchoHook);
        }
    }

    fn run(event: &str, payload: Value) -> Value {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "protocol::agy_protocol_tests::agy_worker",
                "--nocapture",
                "--quiet",
            ])
            .env("AMPLIHACK_TEST_AGY_WORKER", "1")
            .env("AMPLIHACK_TEST_AGY_EVENT", event)
            .env("AMPLIHACK_HOOK_PROTOCOL", "agy")
            .env_remove("AMPLIHACK_RECIPE_RUN_ID")
            .env_remove("AMPLIHACK_HOOK_TEXT")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(payload.to_string().as_bytes())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        assert_eq!(output.status.code(), Some(0));
        let stdout = String::from_utf8_lossy(&output.stdout);
        stdout
            .lines()
            .find_map(|line| serde_json::from_str::<Value>(line.trim()).ok())
            .unwrap_or_else(|| panic!("no JSON answer in {stdout:?}"))
    }

    fn common(event: &str) -> Value {
        json!({"hookEventName": event, "conversationId": "conv-1", "cwd": "/w",
               "transcriptPath": "/t/transcript", "workspacePaths": ["/w"],
               "artifactDirectoryPath": "/a", "modelName": "m", "lastUserInput": "hi",
               "rootConversationId": "conv-1"})
    }

    fn with(event: &str, extra: Value) -> Value {
        let mut payload = common(event);
        for (key, value) in extra.as_object().unwrap() {
            payload[key] = value.clone();
        }
        payload
    }

    #[test]
    fn a_refused_shell_call_is_a_documented_agy_deny() {
        let out = run(
            "PreToolUse",
            with(
                "PreToolUse",
                json!({"stepIdx": 0, "toolCall": {"id": "t1", "name": "run_command",
                    "args": {"CommandLine": "git push --force", "WaitMsBeforeAsync": 0}}}),
            ),
        );
        assert_eq!(
            out,
            json!({"decision": "deny", "reason": "refused: git push --force"})
        );
        let allowed = run(
            "PreToolUse",
            with(
                "PreToolUse",
                json!({"stepIdx": 0, "toolCall": {"id": "t1", "name": "run_command",
                    "args": {"CommandLine": "ls"}}}),
            ),
        );
        assert_eq!(allowed, json!({}));
    }

    #[test]
    fn context_reaches_agy_through_its_documented_fields() {
        let start = run("SessionStart", common("SessionStart"));
        assert_eq!(
            start,
            json!({"injectSteps": [{"systemMessage": {"systemMessage": "session conv-1"}}]})
        );
        let post = run(
            "PostToolUse",
            with(
                "PostToolUse",
                json!({"stepIdx": 1, "result": "file text", "error": "",
                    "toolCall": {"id": "t2", "name": "read_file", "args": {"Path": "/w/a"}}}),
            ),
        );
        assert_eq!(post, json!({"overwriteResult": "file text\n\nsaw Read"}));
    }

    #[test]
    fn stop_keeps_working_once_and_the_loop_guard_holds() {
        let first = run(
            "Stop",
            with(
                "Stop",
                json!({"continuationActive": false, "fullyIdle": true, "executionNum": 1,
                       "terminationReason": "NO_TOOL_CALL", "error": ""}),
            ),
        );
        assert_eq!(
            first,
            json!({"decision": "continue", "reason": "keep going"})
        );
        let again = run(
            "Stop",
            with(
                "Stop",
                json!({"continuationActive": true, "fullyIdle": true, "executionNum": 2,
                       "terminationReason": "NO_TOOL_CALL", "error": ""}),
            ),
        );
        assert_eq!(again, json!({}));
    }

    #[test]
    fn a_tool_check_that_cannot_run_refuses_the_tool() {
        // agy fails open on a non-zero exit, so the refusal must be JSON.
        let out = run("PreToolUse", with("PreToolUse", json!({"stepIdx": 0})));
        assert_eq!(out["decision"], "deny");
    }

    #[test]
    fn invocation_events_are_no_ops() {
        assert_eq!(run("PreInvocation", common("PreInvocation")), json!({}));
    }
}
