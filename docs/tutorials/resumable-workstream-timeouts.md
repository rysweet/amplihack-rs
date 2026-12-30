# Tutorial: Resumable Workstream Timeouts

**Time to Complete**: 20 minutes
**Skill Level**: Intermediate
**Prerequisites**: The `amplihack` CLI, a writable checkout with a remote, and an issue you can work on.

Start a workstream with a small runtime budget, inspect its saved state after
a timeout and resume from a checkpoint if one was recorded.

## What You'll Learn

By the end of this tutorial you will know how to:

1. Run a workstream with a configurable runtime budget
2. Find `timed_out_resumable` in the state file
3. Inspect the preserved worktree, logs, and state files
4. Resume from a preserved workflow checkpoint
5. Interpret heartbeat counts
6. Distinguish automatic cleanup from cleanup of merged branches

---

## Step 1: Create a Workstreams Config

Substitute your issue, branch and task in this example:

```json
[
  {
    "issue": 4032,
    "branch": "fix/restore-settings",
    "description": "Restore saved settings",
    "task": "Preserve user settings during an update",
    "recipe": "default-workflow",
    "max_runtime": 300,
    "timeout_policy": "interrupt-preserve"
  }
]
```

Save it as `workstreams.json`.

What this does:

- gives the run a five-minute budget
- requests interruption if the child is idle at the timeout
- keeps the workstream identity stable through `issue: 4032`

---

## Step 2: Start the Orchestrator

Run the multitask orchestrator directly:

```bash
amplihack multitask run workstreams.json \
  --max-runtime 300 \
  --timeout-policy interrupt-preserve
```

Look for a heartbeat on stderr. Here is an excerpt:

```json
{
  "type": "heartbeat",
  "summary": {
    "running": 1,
    "completed": 0,
    "failed": 0,
    "total": 1
  }
}
```

The summary counts all workstreams. Read the state file for the individual
workstream's lifecycle and checkpoint.

---

## Step 3: Let the Runtime Budget Expire

If the workstream is still running at the five-minute check, look for:

```text
[4032] Past max_runtime (300s), marking timed_out_resumable
```

The message precedes the identity check. With `interrupt-preserve`, a failed
check leaves the state `running`. A confirmed child is interrupted only if its
log is idle. Check the saved state and wait for the child to exit before relaunching.

---

## Step 4: Inspect the Saved State

With `/tmp` as the system temporary directory, inspect the saved state:

```bash
python3 -m json.tool /tmp/amplihack-workstreams/state/ws-4032.json
```

Example fields when a checkpoint was recorded:

```json
{
  "issue": 4032,
  "lifecycle_state": "timed_out_resumable",
  "cleanup_eligible": false,
  "attempt": 1,
  "current_step": "step-12-run-precommit",
  "checkpoint_id": "checkpoint-after-review-feedback",
  "worktree_path": "/home/user/src/amplihack-rs/worktrees/fix/restore-settings",
  "log_file": "/tmp/amplihack-workstreams/log-4032.txt",
  "progress_sidecar": "/tmp/amplihack-workstreams/state/ws-4032.progress.json"
}
```

If the workflow wrote a progress sidecar, inspect it too:

```bash
python3 -m json.tool /tmp/amplihack-workstreams/state/ws-4032.progress.json
```

Use `checkpoint_id` in the state file to check the resume boundary.

---

## Step 5: Resume the Workstream

Run the same command again:

```bash
amplihack multitask run workstreams.json \
  --max-runtime 300 \
  --timeout-policy interrupt-preserve
```

With the same issue number and temporary directory, the orchestrator reads
`state/ws-4032.json`. It reuses `ws-4032` if the directory exists and the
saved state is ineligible for cleanup. It forwards a nonempty `checkpoint_id`
as `resume_checkpoint` to the recipe.

---

## Step 6: Understand the Resume Boundary

The workflow recognizes named checkpoints, including:

- `checkpoint-after-implementation`
- `checkpoint-after-review-feedback`

A timed-out run without a checkpoint can restart from the beginning.

---

## Step 7: Verify Cleanup Gating

Preview explicit cleanup without deleting any files:

```bash
amplihack multitask cleanup workstreams.json --dry-run
```

Automatic cleanup preserves `timed_out_resumable` and can remove a completed
work directory after exit. The explicit command checks for a merged PR and
an existing directory. It can list a resumable directory if the PR merged.

---

## Next Steps

- Use the configuration guide to tune runtime budgets and policies for local or CI automation.
- Use the reference page for lifecycle values, state file schemas, and compatibility details.
- See the [Resumable Workstream Timeouts feature](../features/resumable-workstream-timeouts.md) for the high-level guarantees and trade-offs.
