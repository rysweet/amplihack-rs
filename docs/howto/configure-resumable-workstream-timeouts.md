# How to Configure Resumable Workstream Timeouts

> [Home](../index.md) > How-To > Configure Resumable Workstream Timeouts

This guide shows how to set runtime budgets, preserve workstream identity, inspect saved state, and resume a timed-out workstream without losing its worktree.

---

## Before You Start

Use a real repository checkout and a stable temporary base.

Minimum prerequisites:

- the repository is writable
- the same `issue` value identifies the same workstream across runs
- both runs use the same system temporary directory (`TMPDIR` on Unix)
- you understand which runtime budget and timeout policy you want before launching the workstream

The orchestrator looks for saved state under `amplihack-workstreams` in the system temporary directory. Changing that directory can hide a preserved workstream.

---

## 1. Set the Runtime Budget

Use `max_runtime` when you want timeout to behave like a resumable lifecycle transition instead of an unbounded run.

### CLI

```bash
amplihack multitask run workstreams.json \
  --max-runtime 14400 \
  --timeout-policy interrupt-preserve
```

### Precedence

For a new workstream, `max_runtime` and `timeout_policy` in JSON take
precedence over the CLI flags. The defaults are `7200` seconds and
`continue-preserve`. On resume, saved values override the new settings.

---

## 2. Use a Preservation Timeout Policy

| Policy               | Effect                                                                                                                                | When to use it                                                                                                     |
| -------------------- | ------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------ |
| `interrupt-preserve` | If the child fails the process identity check, the state stays `running`. Otherwise mark the workstream resumable and interrupt the child only if its log is idle. | Use when an idle child should stop. |
| `continue-preserve` | Mark the workstream resumable and let the child run. Its exit can update the state. | Default. Use when the child can finish independently. |

---

## 3. Keep Workstream Identity Stable

Use the same positive `issue` number and temporary directory on each run.

Example workstream config:

```json
[
  {
    "issue": 4032,
    "branch": "fix/restore-settings",
    "description": "Restore saved settings",
    "task": "Preserve user settings during an update",
    "recipe": "default-workflow",
    "max_runtime": 14400,
    "timeout_policy": "interrupt-preserve"
  }
]
```

Use per-workstream overrides when one stream is expected to run much longer than its siblings.

---

## 4. Keep the temporary directory stable

Resumable timeout handling persists state under:

```text
<system temporary directory>/amplihack-workstreams/state/
```

For example, with `/tmp` as the system temporary directory:

```text
/tmp/amplihack-workstreams/state/
```

Typical preserved files:

```text
/tmp/amplihack-workstreams/ws-4032/
/tmp/amplihack-workstreams/log-4032.txt
/tmp/amplihack-workstreams/state/ws-4032.json
/tmp/amplihack-workstreams/state/ws-4032.progress.json
```

Keep the work directory and its state together between attempts.

---

## 5. Inspect the Saved Resume State

After a timeout or interrupt, inspect the durable state file:

```bash
python3 -m json.tool /tmp/amplihack-workstreams/state/ws-4032.json
```

Example output:

```json
{
  "issue": 4032,
  "lifecycle_state": "timed_out_resumable",
  "cleanup_eligible": false,
  "current_step": "step-12-run-precommit",
  "checkpoint_id": "checkpoint-after-review-feedback",
  "worktree_path": "/home/user/src/amplihack-rs/worktrees/fix/restore-settings",
  "log_file": "/tmp/amplihack-workstreams/log-4032.txt"
}
```

That file is the resume contract. The orchestrator does not need to reconstruct this information from logs alone.

---

## 6. Resume from the Latest Preserved Checkpoint

First confirm the original child has exited. Rerun with the same issue and temporary directory. The orchestrator reuses an existing work directory when it finds saved state that is ineligible for cleanup.

```bash
amplihack multitask run workstreams.json \
  --max-runtime 14400 \
  --timeout-policy interrupt-preserve
```

If the saved state points at `checkpoint-after-implementation` or `checkpoint-after-review-feedback`, the nested `default-workflow` run resumes from that named boundary instead of replaying the full workflow.

An empty `checkpoint_id` gives the workflow no named boundary to resume from.

---

## 7. Read the Heartbeat Instead of Guessing

The JSON heartbeat on stderr gives elapsed time and counts for `running`,
`completed`, `failed` and `total`. Read `lifecycle_state`, `current_step`,
`checkpoint_id`, `worktree_path` and `log_file` from the saved state for
each workstream. A summary count alone cannot tell you whether to resume.

---

## 8. Know What Cleanup Will and Will Not Delete

Automatic cleanup checks the lifecycle state after the subprocess exits.

These states are eligible for automatic cleanup:

- `completed`
- `failed_terminal`
- `abandoned`

These states are preserved:

- `timed_out_resumable`
- `interrupted_resumable`
- `failed_resumable`

Explicit `amplihack multitask cleanup` checks for a merged PR on the branch
and an existing work directory, regardless of lifecycle state. Preview it
with `amplihack multitask cleanup workstreams.json --dry-run`.

---

## Related Documentation

- [Resumable workstream timeouts overview](../features/resumable-workstream-timeouts.md)
- [Resumable workstream timeouts reference](../features/resumable-workstream-timeouts.md)
- [Tutorial: resumable workstream timeouts](../tutorials/resumable-workstream-timeouts.md)
