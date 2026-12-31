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

A nonempty `AMPLIHACK_RUNTIME_DIR` must point under the user's home
directory or `/tmp`. The utility returns a valid path as supplied,
without creating or caching it. An invalid path raises an error.

With no override, `git rev-parse --git-common-dir` locates the main checkout.
The utility creates its `.claude/runtime` with owner-only permissions and
caches the path. If Git fails, it does the same in the project directory.

Use `git worktree` to create, list or remove worktrees.

## See also

- [Power-Steering Re-enable Prompt](./power-steering-compaction.md)
- [Troubleshoot Worktree Behavior](../howto/troubleshoot-worktree.md)
- `crates/amplihack-utils/src/worktree.rs`
