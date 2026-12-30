# Power-Steering Re-enable Prompt

The startup prompt in `crates/amplihack-utils/src/power_steering.rs` asks whether to re-enable power steering when a `.disabled` marker exists. It does not compact the context window.

## Re-enabling power steering

When amplihack-rs starts up it calls
`power_steering::prompt_re_enable_if_disabled(project_root)`. That
function:

1. Resolves the shared runtime directory via
   [`worktree::get_shared_runtime_dir`](./worktree-support.md).
2. Checks for a `.disabled` marker file under
   `<runtime>/power-steering/.disabled`.
3. If present **and** the terminal is interactive, prints:
   `Would you like to re-enable it? [Y/n] (30s timeout, defaults to YES):`
4. Defaults to YES on timeout, on empty input, or on non-interactive
   terminals (CI, pipes, tmux without a TTY).
5. Removes the marker file when the user accepts.
6. **Fails open** — any unexpected error returns `Enabled`.

Constants of interest (from `power_steering.rs`):

| Constant          | Value | Meaning                                       |
|-------------------|-------|-----------------------------------------------|
| `TIMEOUT_SECONDS` | `30`  | How long to wait for a Y/n response.          |

## Why fail-open

If anything in the prompt path errors (missing runtime dir, broken
terminal, I/O failure) the function deliberately returns `Enabled`.
Power-steering should default to **on** so that a flaky environment
cannot silently leave it off.

## See also

- [Git Worktree Support](./worktree-support.md) — runtime-dir resolution
  the prompt depends on.
- [Power-Steering Compaction API reference](../reference/power-steering-compaction-api.md)
  — the matching reference page (also marked accordingly).
- `crates/amplihack-utils/src/power_steering.rs`
