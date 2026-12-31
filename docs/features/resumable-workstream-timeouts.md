# Resumable Workstream Timeouts

**A parallel workstream that passes its runtime budget is not discarded at that moment. Its work directory stays until the subprocess exits with a state that is eligible for cleanup.**

> [Home](../index.md) > [Features](README.md) > Resumable Workstream Timeouts

## Quick Navigation

- [How to configure resumable workstream timeouts](../howto/configure-resumable-workstream-timeouts.md)
- [Tutorial: resumable workstream timeouts](../tutorials/resumable-workstream-timeouts.md)
- [Resumable workstream timeouts reference](../reference/resumable-workstream-timeouts.md)

---

## What This Feature Does

1. **The runtime budget is configurable.** `max_runtime` is a number of seconds, `7200` by default. Set it for one workstream in the JSON config, or for all with `--max-runtime`.
2. **A timeout is not terminal.** The orchestrator records `timed_out_resumable` when a running workstream passes its budget. By default the subprocess keeps running.
3. **Commit and push work you want to keep.** A workstream that ends as `failed_terminal` loses its work directory, including uncommitted changes and unpushed commits. Ctrl-C can cause this if it stops the subprocess.
4. **A later run can reuse the directory.** When the work directory was kept, a run with the same `issue` uses it again and starts the workflow at its first step.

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

A run with the same `issue` and temporary directory reuses an existing work directory only if the saved state is readable and ineligible for cleanup. Otherwise the orchestrator replaces it with a fresh clone.

The saved state holds the lifecycle state, cleanup eligibility, current step, checkpoint, worktree path, log path, last PID and exit code, runtime budget and timeout policy.

---

## Lifecycle States

| Lifecycle state | Meaning | Cleanup eligible |
| --- | --- | --- |
| `running` | The subprocess is active. | No |
| `completed` | The subprocess exited with code 0. | Yes |
| `failed_terminal` | The subprocess failed and no checkpoint is saved. | Yes |
| `failed_resumable` | The subprocess failed and the saved state held a `checkpoint_id`. amplihack never sets one. | No |
| `timed_out_resumable` | The runtime budget expired. | No |
| `interrupted_resumable` | No command or signal sets this state. | No |
| `abandoned` | The workstream is disposable. No command sets this state. | Yes |

Read `lifecycle_state` in the saved state to decide whether to resume. The heartbeat on stderr gives only the counts `running`, `completed`, `failed` and `total`, with no count for resumable workstreams.

---

## Resume Boundaries in `default-workflow`

The launcher passes an existing `checkpoint_id` as `resume_checkpoint`. The `workflow-tdd` steps that write tests and implement the change skip work for `checkpoint-after-implementation` or `checkpoint-after-review-feedback`. A checkpoint commit alone does not set this field.

---

## Cleanup Behavior

After exit, the orchestrator removes eligible work directories and keeps the log and saved state.

`amplihack multitask cleanup workstreams.json` removes the directory and saved state for merged pull requests. It skips missing directories, leaving their state files intact. Preview with `--dry-run`.
