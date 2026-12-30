# step-04-setup-worktree: Reattaching a Worktree

`step-04-setup-worktree` in `amplifier-bundle/recipes/workflow-worktree.yaml`
creates an isolated worktree or reuses a suitable one. Before adding a
worktree, `wt_add_idempotent` asks Git to prune stale registrations.

---

## Quick Start

The default workflow resolves a remote base without additional configuration.

```bash
# Run the default workflow
amplihack recipe run default-workflow -c task_description="Fix issue #1234" \
  -c repo_path="$(pwd)"
```

The step works in repositories whose remote default branch is `main`, `master`,
`develop`, or another Git-verified `origin/HEAD` target.

---

## Remote Base Branch Resolution

Without an explicit `base_branch` or strict delivery, a new workflow branch
uses the first valid remote ref in this order.

1. `origin/HEAD`
2. `origin/master`
3. `origin/develop`

`origin/HEAD` is preferred because it represents the remote's configured default
branch. Its symbolic target is accepted only after Git verifies that it resolves
to a remote-tracking ref under `refs/remotes/origin/`; the target may be
`origin/main`, `origin/master`, `origin/develop`, or another remote default. The
fallback refs support clones that do not have `origin/HEAD` populated locally and
repositories that still use `master` or `develop` as the default branch.

### Behavior by Repository Shape

| Remote refs available                   | Selected base ref | Result                                      |
| --------------------------------------- | ----------------- | ------------------------------------------- |
| `origin/HEAD -> origin/main`            | `origin/main`     | Branches from the remote default branch.    |
| `origin/HEAD -> origin/master`          | `origin/master`   | Works without a manual `main` override.     |
| `origin/HEAD -> origin/release`         | `origin/release`  | Uses the Git-verified remote default.       |
| `origin/master` only                    | `origin/master`   | Uses the first supported fallback.          |
| `origin/develop` only                   | `origin/develop`  | Uses the second supported fallback.         |
| none of the supported sources are valid | none              | Fails closed with an actionable error.      |

### Command Shape

For a new workflow branch, the worktree command uses the resolved base ref:

```bash
git worktree add --no-track -b "$BRANCH_NAME" -- "$WORKTREE_PATH" "$BASE_REF"
```

The resolved base is also used for branch currency and wrong-base diagnostics,
so a `master`-based repository is not reported as wrong solely because it lacks
`origin/main`.

### Failure Semantics

If `origin/HEAD`, `origin/master`, and `origin/develop` are all missing or
unresolvable, the step stops before creating a worktree. The failure message
names the checked refs and tells the operator to fetch or configure the remote
default branch. The step does not silently fall back to a local branch,
unqualified ref, or local `HEAD` bootstrap mode.

## Three-State Idempotency Guard

For a derived branch, the workflow checks for name conflicts and protects
uncommitted work and commits ahead of the base. After resolving the name,
it handles three cases.

| Branch and directory | Action |
| --- | --- |
| Clean branch and matching worktree | Reuse the tree and return `created=false`. |
| Branch only | Attach it with `git worktree add -- "$wt" "$branch"`. |
| New branch | Create it from the resolved base with `--no-track`. |

The add helper prunes before inspecting the destination. It refuses nested
worktrees, reuses a matching branch and removes a stale directory before
adding the worktree. It never forces the add.

An explicitly requested existing branch has a separate safeguard. If Git
registers it at a missing path, setup refuses to guess a fallback location.
Inspect `git worktree list` and clear the stale registration before retrying.

## Related Documentation

- [step-03 Idempotency Guards](recipe-step-03-idempotency.md) — Issue-creation deduplication
- [Troubleshoot Worktree](../howto/troubleshoot-worktree.md) — General worktree debugging
- [Worktree Support](../concepts/worktree-support.md) — Feature overview
