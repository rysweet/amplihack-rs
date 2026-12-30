# Pruning stale worktree registrations during setup

`step-04-setup-worktree` creates an isolated git worktree for each workflow
run. When reattaching to an existing branch whose worktree directory was
deleted out of band, `wt_add_idempotent` runs `git worktree prune` before checking the destination and adding the worktree.

**Recipe** `amplifier-bundle/recipes/workflow-worktree.yaml`

---

## Quick Start

The add helper prunes stale registrations automatically.

```bash
# Run the default workflow — step-04 handles stale registrations transparently
amplihack recipe run default-workflow -c task_description="Fix issue #1234" \
  -c repo_path="$(pwd)"
```

If an explicitly targeted branch has an inaccessible registered worktree, setup stops. Check `git worktree list --porcelain` and clear the stale registration before retrying.

---

## Problem

A deleted worktree directory may still have a registration under `.git/worktrees/`. Git then rejects an attempt to add it again.

```
fatal: '<path>' is a missing but already registered worktree;
use 'add -f' to override, or 'prune' or 'remove' to clear
```

## Setup decisions

- Setup reuses a clean, registered worktree on the derived branch when it has no commits ahead of the base. It preserves earlier work by moving to another branch or stopping.
- With a branch but no worktree, setup attaches the branch. For a new branch it creates the worktree from the selected base without tracking the base.
- Before either add, the helper prunes stale registrations. If a directory exists, it checks the branch and reuses a match. It removes a mismatched directory before adding.

See [worktree setup](issue-1121-relative-repo-path.md) for the path and branch checks.

## Reproduction & Verification

In a disposable repository, compare adding a branch with and without pruning.

```bash
# 1. Create a worktree normally
git worktree add ./worktrees/test-branch -b test-branch main

# 2. Delete the directory (simulating cleanup script or interrupted run)
rm -rf ./worktrees/test-branch

# 3. The stale registration blocks the add.
git worktree add ./worktrees/test-branch test-branch
# fatal: './worktrees/test-branch' is a missing but already registered worktree

# 4. Prune stale registrations before adding.
git worktree prune
git worktree add ./worktrees/test-branch test-branch
# ✓ success
```

---

## Related Documentation

- [step-03 Idempotency Guards](step-03-idempotency.md) — Issue-creation deduplication
- Workflow steps use the task worktree to keep changes separate from the caller's checkout.
- [Power Steering Worktree Troubleshooting](../power-steering-worktree-troubleshooting.md) — General worktree debugging
- [Worktree Support](../worktree-support.md) — Feature overview
