# Resumable Workstream Timeouts Reference

> [Home](../index.md) > Reference > Resumable Workstream Timeouts

Field-level contract for configurable timeout handling, durable workstream state, checkpoint-boundary resume, and cleanup gating in the multitask orchestrator.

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

- `ParallelOrchestrator.monitor()` enforces configurable runtime budgets and transitions over-budget workstreams to resumable lifecycle states instead of deleting them.
- Each recipe workstream gets a progress file path in `state/`.
- `timeout_policy`, `lifecycle_state`, and `checkpoint_id` are shipped contract names for automation, reporting, and cleanup decisions.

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

| Value                | Behavior                                                                                                                                         |
| -------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------ |
| `interrupt-preserve` | Interrupt only an idle child whose process ownership is verified. Preserve the work directory, logs and resumable state. |
| `continue-preserve`  | Persist resumable state as soon as the runtime budget is crossed, but keep the subprocess running until it exits on its own or is stopped later. |

---

## Lifecycle States

`lifecycle_state` is the canonical retention and resume signal.

| Value                   | Meaning                                                                | Cleanup eligible |
| ----------------------- | ---------------------------------------------------------------------- | ---------------- |
| `running`               | Active subprocess with a live workstream.                              | No               |
| `completed`             | Terminal success.                                                      | Yes              |
| `failed_terminal`       | Terminal failure with no supported continuation path.                  | Yes              |
| `failed_resumable`      | Failure after durable state exists and the run can be continued.       | No               |
| `timed_out_resumable`   | Runtime budget expired while work remained resumable.                  | No               |
| `interrupted_resumable` | Shutdown, `SIGINT`, or manual stop preserved the run for continuation. | No               |
| `abandoned`             | Operator intentionally marked the workstream disposable.               | Yes              |

Use `lifecycle_state` to distinguish an interrupted run from a terminal failure.

---

## Durable State Layout

### File Layout

| Path                               | Purpose                                                                                  |
| ---------------------------------- | ---------------------------------------------------------------------------------------- |
| `ws-<issue>/`                      | Preserved workstream directory containing launcher files and local workstream artifacts. |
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
  "current_step": "step-12-run-precommit",
  "checkpoint_id": "checkpoint-after-review-feedback",
  "work_dir": "/tmp/amplihack-workstreams/ws-4032",
  "worktree_path": "/home/user/src/amplihack-rs/worktrees/fix/issue-4032-resumable-timeouts",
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

Resume is checkpoint-boundary based.

### Automatic Resume

When a rerun finds:

- the same workstream identity
- preserved `ws-<issue>/` and state files in the same `amplihack-workstreams` directory
- a resumable lifecycle state

the orchestrator reuses the saved worktree and injects the saved resume metadata into the nested workflow run.

For a saved checkpoint, the launcher passes `resume_checkpoint` to the recipe.

### What Resume Does Not Do

Resume does not:

- reconstruct state from logs alone
- depend only on a stale PID-scoped temp file
- pretend arbitrary mid-step replay exists
- delete and recreate the worktree before continuing

---

## Cleanup Eligibility Rules

`completed`, `failed_terminal` and `abandoned` make the work directory
eligible for replacement on startup. A timeout by itself does not.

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
- preserved worktrees are reused, not reconstructed from logs

---

## See Also

- [Resumable workstream timeouts overview](../features/resumable-workstream-timeouts.md)
- [How to configure resumable workstream timeouts](../howto/configure-resumable-workstream-timeouts.md)
- [Tutorial: resumable workstream timeouts](../tutorials/resumable-workstream-timeouts.md)
