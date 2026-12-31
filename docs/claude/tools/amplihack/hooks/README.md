# Claude Code Hook System

Claude Code sends event data as JSON on standard input to `amplihack-hooks`.
Set each event's command in `settings.json`. The bundle's
`amplifier-bundle/tools/amplihack/hooks/README.md` has configuration examples
and a table of native commands.

| Event | Command | Action |
| --- | --- | --- |
| SessionStart | `amplihack-hooks session-start` | Capture the original request and load project context and preferences. |
| UserPromptSubmit | `amplihack-hooks user-prompt-submit` | Add [preference reminders](USER_PROMPT_SUBMIT_README.md) when enabled. |
| PreToolUse | `amplihack-hooks pre-tool-use` | Check a tool call before it runs and refuse unsafe commands. |
| PostToolUse | `amplihack-hooks post-tool-use` | Record tool usage and check file operations. |
| PreCompact | `amplihack-hooks pre-compact` | Save the transcript path and byte count in the session's `logs/compaction_metadata.jsonl`. The transcript stays in place. |
| Stop | `amplihack-hooks stop` | Decide whether the agent can end its turn. |
| SessionEnd | `amplihack-hooks session-end` | Run session teardown. |

## Creating a New Hook

Implement `Hook` in `crates/amplihack-hooks/src/`. Supply `name()` and
`process()`. Register the subcommand in `bins/amplihack-hooks/src/main.rs`
and pass the hook to `run_hook`, which handles JSON input and output.
Run `cargo test --locked -p amplihack-hooks` from the repository root.

## Data Storage

The native `amplihack-hooks` binary does not write its metrics or
session state into the project. It writes under `runtime/` in the hook state
root, with one directory per session. For example, PostToolUse metrics go to
`runtime/sessions/<session_key>/metrics/post_tool_use_metrics.jsonl`. The state
root is `$AMPLIHACK_HOME` when that is an absolute path with no `..` component
and not a Git checkout, and `$HOME/.amplihack` otherwise. See the
[Hook State Root Reference](../../../../reference/hook-state-root.md).

## Error Handling

The native `Hook` trait in `crates/amplihack-hooks/src/protocol.rs`
defines each hook's failure policy. The default, `FailurePolicy::Open`,
allows the session to continue on error. A hook that must reject the
operation on error can select `FailurePolicy::Closed`.

Log enough context to diagnose a failure. Choose the severity to match
the error and remove sensitive paths and tokens from diagnostics.

## Continuous Work Mode (Lock System)

Use `/amplihack:lock` to enable continuous work and `/amplihack:unlock`
to disable it. When `<project>/.claude/runtime/locks/.lock_active` exists,
the stop hook can block a stop and return a continuation prompt. At the
iteration limit it clears the lock and allows the turn to end.
