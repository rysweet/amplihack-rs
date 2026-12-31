# Power Steering Worktree Support

Each worktree has its own power steering configuration and disable marker.
Disabling the check in the main checkout leaves linked worktrees alone.

## Disabling Power Steering

From the root of the worktree where you want to skip the check, run

```bash
mkdir -p .claude/runtime/power-steering
touch .claude/runtime/power-steering/.disabled
```

The stop hook checks only that marker. To remove it, answer yes to the
[startup prompt](../../concepts/power-steering-compaction.md) or run
`rm .claude/runtime/power-steering/.disabled` in the same worktree.

Setting `AMPLIHACK_SKIP_POWER_STEERING` skips the check and the prompt
for processes that inherit the variable. The check is also off when
`.claude/tools/amplihack/.power_steering_config` is absent or its JSON
sets `"enabled": false`. Removing the marker alone leaves these settings intact.

## Repeated stops

Each session has its own `session_count`. Power steering allows the first
stop and checks subsequent attempts for unfinished work. There is no
automatic approval after a fixed number of blocks. If the same blocker
persists, address the reason in the stop message or
[troubleshoot the session state](troubleshooting.md).
