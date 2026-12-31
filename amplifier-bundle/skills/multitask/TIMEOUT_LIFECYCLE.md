# Multitask Timeout & Lifecycle

## Set a time budget

Run from the repository with a [workstreams JSON file](reference.md#json-config-format).
Each child's clock starts when it launches. The default budget is 7200 seconds
(two hours) and the default policy is `continue-preserve`.

```bash
amplihack multitask run workstreams.json --max-runtime 3600 --timeout-policy interrupt-preserve
```

The options set defaults for the run. To give one workstream a different
budget or policy, set `max_runtime` or `timeout_policy` in its JSON entry.
For example, the linked entry keeps its 10800-second budget and continues
running despite the command options above. Saved values for the same issue
take precedence over both.

The command rejects an unknown `--timeout-policy`. The JSON reader accepts
any policy string, but only the exact string `interrupt-preserve` enables
interruption. Supply the budget as a nonnegative integer in seconds.
A quoted number fails JSON configuration parsing. Zero makes the workstream
eligible for timeout at the first monitor check.

## Timeout policies

The monitor checks timeouts before collecting status, then waits 10 seconds
between passes. When a verified child reaches its budget, the monitor
records `timed_out_resumable` in the state file and applies the policy.

- **`continue-preserve`** leaves the child running. Use it for work that
  should continue past the budget.
- **`interrupt-preserve`** checks that the child belongs to the workstream
  and that its log has been idle for at least `AMPLIHACK_IDLE_TIMEOUT_SECS`
  (default 300 seconds). If both checks pass, the monitor kills only the
  direct child and waits for it to exit. A recipe step's shell and its
  command can keep running in the work directory. A recent log update
  or a failed log check leaves the child running.

For either policy, the status check counts a live, verified child as
`running` again. Monitoring continues even if the saved state says
`timed_out_resumable`. The monitor stops counting a child when it exits
or when it can no longer verify the process against the saved workstream
and process details. A process record older than `max_runtime + 3600`
seconds no longer passes verification. Expiry alone does not stop the child.

## Lifecycle states

| State | Meaning |
| --- | --- |
| `pending` | Prepared for launch |
| `running` | Child launched |
| `completed` | Normal completion with exit code zero |
| `failed_resumable` | Nonzero exit with a checkpoint ID |
| `failed_terminal` | Nonzero exit without a checkpoint ID |
| `timed_out_resumable` | Budget reached, possibly with a live child |
| `interrupted_resumable` | Reserved for shutdown cleanup, which the command does not reach |
| `abandoned` | Marked for cleanup |

On exit, the monitor retains an `interrupt-preserve` timeout. Otherwise it
records completion or failure. Ctrl+C does not stop the monitor. A terminal
also sends it to the children, and a child that it ends is recorded by its
exit status like any other. Without a checkpoint ID that is `failed_terminal`,
and the monitor then removes the work directory. Save any work you need
from that directory before you press Ctrl+C.

## State and resumption

Run `amplihack multitask status` to read saved state. Use `--base-dir DIR`
to inspect a different artifact directory. The command reads saved files
and does not check for live processes.

Before resuming, check the work directory for a live child or recipe step
and stop any processes from the previous run that are still working there.
If you resume the same issue while a step is still running, the two
runs can write to the same files in the shared work directory.

To resume, run `amplihack multitask run workstreams.json` with the same
issue number. The orchestrator restores saved fields including the branch,
description, worktree path, attempt count and timeout settings. It reuses
the existing work directory if the saved state is ineligible for cleanup.
In recipe mode a saved `checkpoint_id` becomes `resume_checkpoint` in
the recipe context. The recipe determines how to use it.

Look under `amplihack-workstreams` in the system temporary directory.

- `state/ws-<issue>.json` holds the lifecycle state, `current_step`,
  checkpoint, paths and process details. The orchestrator writes a temporary
  file and renames it into place. New state files use mode `0600` on Unix.
- `state/ws-<issue>.progress.json` is the path supplied to the recipe for
  progress updates. The status command skips these files.
- `log-<issue>.txt` captures the child's standard output. Set
  `AMPLIHACK_MAX_LOG_BYTES` to change the 104857600-byte (100 MiB) limit.
  Lines that do not fit still go to the console. When capture ends, the
  log records how many bytes were discarded. A capped log can appear idle
  even while the child produces output.

## Cleanup

After an exit, the monitor removes work directories eligible for automatic
cleanup (`completed`, `failed_terminal` or `abandoned`) and keeps the logs.
It leaves resumable directories in place.

```bash
amplihack multitask cleanup workstreams.json --dry-run
amplihack multitask cleanup workstreams.json
```

Preview the list first. Explicit cleanup checks the pull request for each
configured branch with `gh`. If it has merged and the work directory exists,
cleanup removes that directory and its state file regardless of lifecycle
state. Logs remain separate.
