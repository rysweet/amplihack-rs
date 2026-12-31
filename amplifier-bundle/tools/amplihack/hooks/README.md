# amplihack hook subcommands (native Rust)

The native `amplihack-hooks` binary handles hook events for Claude Code,
Amplifier and Copilot.

## Wiring `settings.json`

Reference the native binary by name in `settings.json` instead of a
filesystem path:

```json
{
  "hooks": {
    "Stop": [
      {
        "hooks": [
          { "type": "command", "command": "amplihack-hooks stop", "timeout": 30000 }
        ]
      }
    ],
    "PostToolUse": [
      {
        "matcher": "*",
        "hooks": [
          { "type": "command", "command": "amplihack-hooks post-tool-use" }
        ]
      }
    ],
    "SessionEnd": [
      {
        "hooks": [
          { "type": "command", "command": "amplihack-hooks session-end" }
        ]
      }
    ]
  }
}
```

`session-end`, `session-stop` and `session-stop-event` run `SessionStopHook`
for whole-session teardown. Use `stop` for the end of an agent turn.

`amplihack install` rewrites any stale `settings.json` that still
references `~/.claude/tools/amplihack/hooks/<name>.py` to the equivalent
native command on next install. Users who hand-edited `settings.json`
should re-run `amplihack install` to trigger the auto-heal.

## Pre-commit (`precommit-prefs`)

`precommit-prefs` is a no-op subcommand invoked by **git** (typically
from `.git/hooks/pre-commit`), not by Claude Code. It drains stdin and
exits 0; it does not log, echo, or persist the payload.

```bash
# .git/hooks/pre-commit
#!/usr/bin/env bash
amplihack-hooks precommit-prefs < /dev/null
```

## API

The Rust crate exposes hook entry points behind module paths under
`amplihack_hooks::*`:

- `amplihack_hooks::stop::StopHook::process` — Stop
- `amplihack_hooks::session_stop::SessionStopHook::process` — SessionEnd / SessionStop
- `amplihack_hooks::post_tool_use::PostToolUseHook::process` — PostToolUse
- `amplihack_hooks::user_prompt::UserPromptSubmitHook::process` — UserPromptSubmit
- `amplihack_hooks::precommit_prefs::run` — pre-commit no-op drain

## Migrating path-based settings

| Legacy command file       | Native command                      |
| ------------------------- | ----------------------------------- |
| `stop.py`                 | `amplihack-hooks stop`              |
| `post_tool_use.py`        | `amplihack-hooks post-tool-use`     |
| `user_prompt_submit.py`   | `amplihack-hooks user-prompt-submit`|
| `session_end.py`          | `amplihack-hooks session-end`       |
| `session_stop.py`         | `amplihack-hooks session-stop`      |
| `session_start.py`        | `amplihack-hooks session-start`     |
