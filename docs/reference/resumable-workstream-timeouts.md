# Resumable Workstream Timeouts Reference

> [Home](../index.md) > Reference > Resumable Workstream Timeouts

Field-level contract for configurable timeout handling, durable workstream state, reuse of a kept work directory, and cleanup in the multitask orchestrator.

Most ways a workstream can end remove its work directory. Commit and push any
work that has to be kept.

## Contents

- [Contract Status](#contract-status)
- [Workstream Identity](#workstream-identity)
- [Configuration Inputs and Precedence](#configuration-inputs-and-precedence)
- [Lifecycle States](#lifecycle-states)
- [Durable State Layout](#durable-state-layout)
- [Progress and Heartbeat Contracts](#progress-and-heartbeat-contracts)
- [Resume Contract](#resume-contract)
- [Cleanup Eligibility Rules](#cleanup-eligibility-rules)
- [Determinism and Security Invariants](#determinism-and-security-invariants)

---

## Contract Status

- `ParallelOrchestrator.monitor()` marks a workstream that passes its runtime budget as `timed_out_resumable`. What happens when its process exits depends on the [timeout policy](#timeout_policy-values).
- Each recipe workstream gets a progress file path in `state/`.
- `timeout_policy` and `lifecycle_state` decide whether a work directory is kept. `checkpoint_id` is a field of the state file that the program never fills in.

---

## Workstream Identity

Workstreams live in `amplihack-workstreams` under the system temporary
directory. On Linux, this is `$TMPDIR/amplihack-workstreams` when `TMPDIR`
is set and `/tmp/amplihack-workstreams` otherwise. Both tables use paths relative
to that directory.

| Asset                            | Ownership rule                                                    |
| -------------------------------- | ----------------------------------------------------------------- |
| `ws-<issue>/`                    | Working directory for the multitask stream identified by `issue`. |
| `log-<issue>.txt`                | Persistent log for that same workstream identity.                 |
| `state/ws-<issue>.json`          | Canonical durable state for that workstream identity.             |
| `state/ws-<issue>.progress.json` | Durable progress sidecar for that workstream identity.            |

Rules:

- the same `issue` in the same directory identifies the same resumable workstream
- change either one and you have created a new workstream
- branch name, task text, or description may evolve, but identity must remain stable across retry, cleanup, and report paths

---

## Configuration Inputs and Precedence

| Field | CLI flag | Default |
| --- | --- | --- |
| `max_runtime` | `--max-runtime` (seconds) | `7200` |
| `timeout_policy` | `--timeout-policy` | `continue-preserve` |

A per-workstream JSON value overrides the CLI default. When a saved state
contains a runtime or policy, that value takes precedence on resume.

### `timeout_policy` Values

| Value | Behavior |
| --- | --- |
| `continue-preserve` (default) | Saves `timed_out_resumable` when the budget is crossed and lets the process run on. When the process exits, the state becomes `completed` or `failed_terminal`, and the work directory is removed. |
| `interrupt-preserve` | Stops the process only if its log is idle and its ownership is verified. Once marked, the workstream stays `timed_out_resumable` after its process exits, and the work directory is kept. |

---

## Lifecycle States

`lifecycle_state` decides whether the work directory is kept.

| Value                   | Meaning                                                                | Cleanup eligible |
| ----------------------- | ---------------------------------------------------------------------- | ---------------- |
| `running`               | Active subprocess with a live workstream.                              | No               |
| `completed`             | Terminal success.                                                      | Yes              |
| `failed_terminal`       | The process failed. The work directory is removed, with any uncommitted work in it. | Yes |
| `failed_resumable`      | The process failed and the saved state holds a `checkpoint_id`. Nothing writes that field, so a failure ends as `failed_terminal`. | No |
| `timed_out_resumable`   | The runtime budget expired. Under `continue-preserve` this lasts only until the process exits. | No |
| `interrupted_resumable` | Reserved for shutdown cleanup. No signal or command sets it. | No |
| `abandoned`             | Operator intentionally marked the workstream disposable.               | Yes              |

Ctrl+C does not preserve a run. In a terminal it also reaches the child
processes, and a workstream stopped that way normally ends as
`failed_terminal`, so its work directory is removed.

---

## Durable State Layout

### File Layout

| Path                               | Purpose                                                                                  |
| ---------------------------------- | ---------------------------------------------------------------------------------------- |
| `ws-<issue>/`                      | Work directory containing launcher files and local workstream artifacts.                 |
| `log-<issue>.txt`                  | Persistent log for the workstream.                                                       |
| `state/ws-<issue>.json`            | Canonical durable workstream state file.                                                 |
| `state/ws-<issue>.progress.json`   | Durable progress sidecar keyed by workstream identity.                                   |

### Example state file fields

This example uses `/tmp` as the system temporary directory.

```json
{
  "issue": 4032,
  "recipe": "default-workflow",
  "lifecycle_state": "timed_out_resumable",
  "cleanup_eligible": false,
  "attempt": 2,
  "last_pid": 424242,
  "last_exit_code": -15,
  "current_step": "unknown",
  "checkpoint_id": "",
  "work_dir": "/tmp/amplihack-workstreams/ws-4032",
  "worktree_path": "",
  "log_file": "/tmp/amplihack-workstreams/log-4032.txt",
  "progress_sidecar": "/tmp/amplihack-workstreams/state/ws-4032.progress.json",
  "created_at": "2026-04-01T06:10:00Z",
  "updated_at": "2026-04-01T06:25:12Z"
}
```

### Rules

- State writes use atomic replacement in `state/`.
- Startup reuses an existing work directory when saved state exists and is not cleanup-eligible.
- Logs are retained independently of the workstream directory.

---

## Progress and Heartbeat Contracts

The progress path is keyed by issue, so it stays the same across process
changes. The launcher exports `AMPLIHACK_WORKSTREAM_PROGRESS_FILE` and
passes `workstream_progress_file` in recipe context. The checkpoint record
stores the same path as `progress_sidecar`.

### Report Output

`report()` surfaces the same contract for each workstream:

- lifecycle state
- runtime
- resume checkpoint
- preserved worktree path
- log path
- cleanup eligibility

---

## Resume Contract

A later run with the same `issue` can use a kept work directory again. The
workflow then starts at its first step.

### Automatic Resume

The orchestrator reuses the work directory when all of these hold:

- the saved state file for the `issue` can be read
- the saved state is not cleanup-eligible
- `ws-<issue>/` still exists in the same `amplihack-workstreams` directory

Otherwise it removes any leftover directory and clones the default branch again.

The launcher passes a nonempty saved `checkpoint_id` to the recipe as
`resume_checkpoint`. The program does not record checkpoints, so the field is
normally empty and no step is skipped.

### What Resume Does Not Do

Resume does not:

- continue from the step where the last run stopped
- reconstruct state from logs
- recover uncommitted work from a directory that was removed

---

## Cleanup Eligibility Rules

`completed`, `failed_terminal` and `abandoned` make the work directory
disposable. The orchestrator removes it soon after the process exits, or when
a later run starts. The log stays. A timeout by itself does not make the
directory disposable.

The explicit `multitask cleanup` command checks the branch’s PR state
independently. If the PR has merged and the work directory exists, it
removes the directory and its state file even if the saved state is
resumable. Use `--dry-run` to inspect the selection first.

## Determinism and Security Invariants

The feature relies on these invariants:

- timeout and resume decisions use durable orchestrator-owned signals
- `lifecycle_state` is persisted explicitly instead of inferred from log text
- timeout alone never marks a workstream cleanup-eligible
- state files and progress sidecars share the `state/` directory
- state writes use atomic replace semantics
- a kept work directory is reused, not reconstructed from logs

---

## See Also

- [Resumable workstream timeouts overview](../features/resumable-workstream-timeouts.md)
- [How to configure resumable workstream timeouts](../howto/configure-resumable-workstream-timeouts.md)
- [Tutorial: resumable workstream timeouts](../tutorials/resumable-workstream-timeouts.md)
