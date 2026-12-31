# Git Worktree Support

## What this gives you

Each worktree has its own [power steering marker and configuration](../features/power-steering/worktree-support.md).
For example, creating `.claude/runtime/power-steering/.disabled` in
`~/code/myproj` leaves the check in `~/code/myproj-feat-x` alone.
The stop hook counts attempts separately for each session.

## How it resolves

The launch prompt and stop hook use the project directory for the
current session. They do not use the separate `get_shared_runtime_dir`
utility in `crates/amplihack-utils/src/worktree.rs`.

For callers that request a shared directory, that utility accepts a
nonempty `AMPLIHACK_RUNTIME_DIR` after checking it lies under the user's
home directory or `/tmp`. Otherwise it uses `git rev-parse --git-common-dir`
to locate the main checkout's `.claude/runtime`. If Git cannot resolve
the common directory, the utility uses the project's `.claude/runtime`.
It creates the resolved directory with owner-only permissions and caches
the result in the process.

Use `git worktree` to create, list or remove worktrees.

## See also

- [Power-Steering Re-enable Prompt](./power-steering-compaction.md)
- [Troubleshoot Worktree Behavior](../howto/troubleshoot-worktree.md)
- `crates/amplihack-utils/src/worktree.rs`
