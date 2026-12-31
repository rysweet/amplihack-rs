# Power-Steering Re-enable Prompt

At startup, `maybe_prompt_re_enable_power_steering` in
`crates/amplihack-cli/src/commands/launch/power_steering.rs` checks the
project's `.claude/runtime/power-steering/.disabled` marker.

## Re-enabling power steering

Subprocess-safe mode (`--subprocess-safe`) and `AMPLIHACK_SKIP_POWER_STEERING`
each suppress the prompt and leave the marker alone. Otherwise, if the marker
exists, the CLI asks

```text
Would you like to re-enable it? [Y/n] (30s timeout, defaults to YES):
```

Answer `n` or `no` to keep the marker. The CLI ignores case and surrounding
whitespace. Any other answer, a timeout or an input error makes the CLI
try to remove the marker. If removal fails, check the warning and the
file permissions.

The prompt affects only this [worktree](./worktree-support.md).
The stop hook still needs an enabled [power steering configuration](../features/power-steering/worktree-support.md).
