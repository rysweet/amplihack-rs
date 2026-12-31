# UserPromptSubmit Hook

## Overview

The hook can remind the model of user preferences as earlier context
falls out of the conversation. The `text.prompt_preferences` setting
controls reminders. Recipe steps receive the file at session start and
skip these reminders.

## Implementation Details

### File Location

`crates/amplihack-hooks/src/user_prompt/`

### Hook Type

`UserPromptSubmit` - Triggered before processing each user message

### Input Format

```json
{
  "session_id": "string",
  "transcript_path": "path",
  "cwd": "path",
  "hook_event_name": "UserPromptSubmit",
  "prompt": "user's prompt text"
}
```

### Output Format

```json
{
  "hookSpecificOutput": {
    "hookEventName": "UserPromptSubmit",
    "additionalContext": "## User Preferences\n- **Verbosity**: balanced"
  }
}
```

When there is no context to add, the hook returns `{}`.

## Features

### 1. Preference File Resolution

The hook tries the framework's `.claude/context/USER_PREFERENCES.md`,
then `USER_PREFERENCES.md` in the project root. An unreadable file
produces a warning.

### 2. Preference Extraction

The hook reads key-value table rows first. If there are none, it looks for
`### Key` headings followed by values. It omits `(not set)` and marks
learned patterns only when their section has content beyond comments.

### 3. Additional context

A prompt that references an agent can also receive its memory context,
even when there are no preferences to include.

### 4. Error Handling

`UserPromptSubmitHook` implements the Rust `Hook` trait and selects
`FailurePolicy::Open` so a processing error lets the session continue.

## Testing

From the repository root, run the prompt tests for preference extraction,
context generation and hook output.

```bash
cargo test -p amplihack-hooks --lib user_prompt::tests
```

## Integration with Session Start Hook

Session start provides project context. Prompt submission can refresh
preferences and include context specific to the request.

## Troubleshooting

### Issue: Preferences not being injected

Check the setting, whether the prompt belongs to a recipe step, and the
location and format of the preferences file.

### Issue: Hook not being called

Verify that the event is registered and the command is available to the host.

```bash
command -v amplihack-hooks
```

## Performance

Measure the installed `amplihack-hooks user-prompt-submit` command with
representative prompts. Separate the cost of reading preferences from
memory retrieval for referenced agents.

## Related Files

- **Prompt handling**: `crates/amplihack-hooks/src/user_prompt/`
- **Session start**: `crates/amplihack-hooks/src/session_start/`
- **Path resolution**: `crates/amplihack-types/src/paths/`
- **Preferences file**: `~/.amplihack/.claude/context/USER_PREFERENCES.md`

## References

- Claude Code Hook System: [Official Documentation]
- Amplihack Philosophy: `~/.amplihack/.claude/context/PHILOSOPHY.md`
- User Preferences Guide: `~/.amplihack/.claude/context/USER_PREFERENCES.md`
- Priority Hierarchy: `~/.amplihack/.claude/context/USER_REQUIREMENT_PRIORITY.md`
