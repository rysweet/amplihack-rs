# Resumable Workstream Timeouts

**A parallel workstream that passes its runtime budget keeps its files and saved state, so a later run can continue it.**

> [Home](../index.md) > [Features](README.md) > Resumable Workstream Timeouts

## Quick Navigation

- [How to configure resumable workstream timeouts](../howto/configure-resumable-workstream-timeouts.md)
- [Tutorial: resumable workstream timeouts](../tutorials/resumable-workstream-timeouts.md)
- [Resumable workstream timeouts reference](../reference/resumable-workstream-timeouts.md)

---

## What This Feature Does

1. **The runtime budget is configurable.** `max_runtime` is a number of seconds, `7200` by default. Set it for one workstream in the JSON config, or for all with `--max-runtime`.
2. **A timeout is not terminal.** The orchestrator records `timed_out_resumable` when a running workstream passes its budget. By default the subprocess keeps running.
3. **Files are preserved.** The work directory, log and saved state stay in place until the workstream reaches a state that is eligible for cleanup.
4. **A later run resumes at a checkpoint.** It reuses the preserved work directory and passes the saved checkpoint to the workflow.

This applies to `amplihack multitask run` and to the parallel workstreams of `smart-orchestrator`, which run with the default budget and policy unless the JSON config sets others.

---

## Timeout Policy

| Policy | Effect |
| --- | --- |
| `continue-preserve` (default) | Mark the workstream resumable and let the subprocess run. Its exit then sets the final state. |
| `interrupt-preserve` | Mark the workstream resumable, and stop the subprocess only when its log shows no activity. A subprocess that fails the identity check is left alone and its state stays `running`. |

The log counts as idle after 300 seconds without growth. `AMPLIHACK_IDLE_TIMEOUT_SECS` changes that.

### Set a budget and stop an idle subprocess

```bash
amplihack multitask run workstreams.json \
  --max-runtime 14400 \
  --timeout-policy interrupt-preserve
```

`max_runtime` and `timeout_policy` in the JSON config take precedence over these options. When saved state exists, its values take precedence over both.

---

## Workstream Identity and Saved State

The orchestrator keeps its files under `amplihack-workstreams` in the system temporary directory (`TMPDIR` on Unix, otherwise `/tmp`), named by the workstream's `issue`:

- `ws-<issue>/`: the work directory
- `log-<issue>.txt`: the output of the subprocess
- `state/ws-<issue>.json`: the saved state

A run continues a workstream only when it has the same `issue` and the same temporary directory. The work directory is reused when saved state exists and is not eligible for cleanup. Otherwise it is removed and cloned again.

The saved state holds the lifecycle state, cleanup eligibility, current step, checkpoint, worktree path, log path, last PID and exit code, runtime budget and timeout policy.

---

## Lifecycle States

| Lifecycle state | Meaning | Cleanup eligible |
| --- | --- | --- |
| `running` | The subprocess is active. | No |
| `completed` | The subprocess exited with code 0. | Yes |
| `failed_terminal` | The subprocess failed and no checkpoint is saved. | Yes |
| `failed_resumable` | The subprocess failed after a checkpoint was saved. | No |
| `timed_out_resumable` | The runtime budget expired. | No |
| `interrupted_resumable` | The orchestrator was interrupted and stopped the subprocess. | No |
| `abandoned` | The workstream is disposable. No command sets this state. | Yes |

Read `lifecycle_state` in the saved state to decide whether to resume. The heartbeat on stderr gives only the counts `running`, `completed`, `failed` and `total`, with no count for resumable workstreams.

---

## Resume Boundaries in `default-workflow`

A saved `checkpoint_id` reaches the workflow as `resume_checkpoint`. With either of these values, `default-workflow` skips the steps that write the tests and the implementation:

- `checkpoint-after-implementation`
- `checkpoint-after-review-feedback`

It cannot replay part of a step. With no saved checkpoint, the workflow starts at its first step in the preserved work directory.

---

## Cleanup Behavior

When a subprocess has exited, the orchestrator removes the work directory of a workstream that is eligible for cleanup. The log and the saved state stay.

`amplihack multitask cleanup workstreams.json` follows another rule: it removes the work directory and saved state of each workstream whose pull request has merged, whatever its lifecycle state. Preview it with `--dry-run`.
