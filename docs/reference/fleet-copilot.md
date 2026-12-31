# Fleet Co-Pilot: Autonomous Lock Mode

The fleet co-pilot is lock mode with a written goal. When you use the
`fleet-copilot` skill, the agent formulates a goal, records it, enables lock
mode and starts working. See the [fleet command reference](fleet-command.md)
for the `fleet` subcommands.

## Quick Start

Use the skill and say what you want done:

```
/fleet-copilot implement OAuth2 login with PKCE flow and add integration tests
```

The skill tells Claude to:

1. Formulate a goal and definition of done from your words
2. Write the goal to `.claude/runtime/locks/.lock_goal`
3. Enable lock mode with `amplihack lock`
4. Start working immediately

To lock without a goal file, use `/amplihack:lock`. Text typed after it becomes
the message the agent sees when it tries to stop:

```
/amplihack:lock fix the auth bug, make sure all tests pass, then create a PR
```

## CLI Commands

### fleet setup

Check for `azlin` and the `az` CLI. It reports a missing `azlin` and does not
install it:

```
amplihack fleet setup
```

### fleet copilot-status

Show whether lock mode is active, and the current goal:

```
amplihack fleet copilot-status
```

### fleet copilot-log

View the decisions recorded in the decision log (what was decided and why).
The Stop hook does not write to this log:

```
amplihack fleet copilot-log
amplihack fleet copilot-log --tail 5     # last 5 decisions
```

## How It Works

While `.lock_active` exists, the Stop hook blocks each attempt to stop, up to
that threshold, and gives the agent a continuation prompt. It takes the prompt from the first
usable source:

1. `.claude/runtime/locks/.lock_message`
2. `.claude/runtime/locks/.continuation_prompt`
3. A default telling the agent to continue until the task is complete

Without a session state root the hook approves at once and leaves the lock in
place. It does not read the goal file or judge progress towards it.

## Ending Lock Mode

Lock mode ends when:

- **You unlock it**: run `/amplihack:unlock` or `amplihack unlock`
- **The safety valve trips**: the 50th attempt to stop is approved by default
  (`AMPLIHACK_MAX_LOCK_ITERATIONS`), and the Stop hook removes the lock and
  goal files

## Files

| File or command | Purpose |
| --- | --- |
| `.claude/runtime/locks/.lock_active` | Lock state (exists = locked) |
| `.claude/runtime/locks/.lock_goal` | Goal and definition of done |
| `.claude/runtime/copilot-decisions/decisions.jsonl` | Decision log read by `fleet copilot-log` |
| `amplihack lock`, `amplihack unlock`, `amplihack lock-status` | Lock, unlock and check |
| `crates/amplihack-hooks/src/stop/lock.rs` | Lock handling in the Stop hook |
