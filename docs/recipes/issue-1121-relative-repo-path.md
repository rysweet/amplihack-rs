# Relative-Path-Safe, Idempotent Worktree Setup

`step-04-setup-worktree` accepts a relative `repo_path` such as `-c repo_path="."`. It compares absolute paths so a re-run can reuse a matching clean worktree without trying to add it twice.

**Affects:**
- `amplifier-bundle/recipes/workflow-worktree.yaml` — `step-04-setup-worktree`

---

## Quick Start

No configuration is required. Both absolute and relative `repo_path` values are
now handled identically. The following invocations are equivalent and both
succeed on first run and on every re-run:

```bash
# Absolute repo_path
amplihack recipe run default-workflow \
  -c task_description="Fix issue #1234" \
  -c repo_path="$(pwd)"

# Relative repo_path
amplihack recipe run default-workflow \
  -c task_description="Fix issue #1234" \
  -c repo_path="."
```

Running the setup step a second time when the worktree already exists prints:

```
INFO: Branch 'feat-issue-1234' and worktree '/abs/repo/worktrees/feat-issue-1234' already exist and are clean — reusing.
```

and the step exits `0` with `created=false`. It **never** prints
`fatal: '...' already exists` and **never** exits `128` for an already-present,
matching worktree.

---

## Matching a worktree

Git reports absolute paths in `git worktree list --porcelain`. Comparing a relative path directly with that output can miss a registration and cause `git worktree add` to exit 128 with `already exists`.

### 1. Canonicalize `repo_path` once, early

Immediately after the step validates it is inside a work tree and `cd`s into
`repo_path`, it canonicalizes the path:

```bash
cd "$REPO_PATH"
git rev-parse --is-inside-work-tree >/dev/null 2>&1 || { ... }
# Canonicalize so every derived WORKTREE_PATH is absolute and matches
# `git worktree list --porcelain` output.
REPO_PATH="$(pwd -P)"
```

`pwd -P` resolves symlinks. Setup anchors new paths at the main repository even when the caller is a linked worktree. It matches the entire `worktree <path>` line in Git's listing.

### 2. Idempotent, guarded `git worktree add`

For non-alias worktrees, `wt_add_idempotent` prunes stale registrations and checks the destination before adding. Its core logic is shown below.

```bash
# wt_add_idempotent MODE WORKTREE_PATH BRANCH_NAME [REF]
#   MODE ∈ attach | track | create
wt_add_idempotent() {
  local mode="$1" wt="$2" branch="$3" ref="${4:-}"
  git worktree prune 2>/dev/null || true          # drop stale registrations
  if [ -d "$wt" ]; then
    local cur
    cur="$(git -C "$wt" symbolic-ref --short HEAD 2>/dev/null || true)"
    if [ "$cur" = "$branch" ]; then
      return 0                                     # already correct — reuse
    fi
    git worktree remove --force "$wt" 2>/dev/null || rm -rf "$wt"
  fi
  case "$mode" in
    attach) git worktree add -- "$wt" "$branch" ;;
    track)  git worktree add --track -b "$branch" -- "$wt" "origin/$branch" ;;
    create) git worktree add --no-track -b "$branch" -- "$wt" "$ref" ;;
  esac
}
```

> **`--` placement matters.** Git stops parsing options at `--`, so every
> option (`-b`, `--track`) must appear **before** the separator. `create`
> therefore uses `add --no-track -b "$branch" -- "$wt" "$ref"` (not `add -- "$wt" -b …`,
> which git rejects because `-b` after `--` is read as a pathspec). This
> mirrors the existing `--track` form and preserves the flag-injection guard
> the `--` separator provides.

Key guarantees:

- **Never `git worktree add --force` unconditionally.** A blind `--force` can
  silently clobber a legitimately populated directory. The helper only removes a
  directory *after* confirming its checked-out branch does **not** match the
  target.
- **Reuse when the branch already matches.** A present directory whose `HEAD`
  is the target branch is reused as-is (`return 0`), so no data is lost.
- **Repair when it does not match.** A stale / mismatched directory is removed
  (`git worktree remove --force`, falling back to `rm -rf`) and re-added.
- **Prune first.** `git worktree prune` clears registrations left dangling by a
  partial prior run, so a present-but-unregistered directory still converges.
- **Validation preserved.** The helper is only ever reached after branch names
  pass `git check-ref-format`, and it always uses the `--` end-of-options
  separator, so path/branch values can never be interpreted as flags.

---

## Behavior Matrix

`step-04-setup-worktree` converges for every combination of
registration state, on-disk presence, and `repo_path` form:

| `repo_path` | Worktree registered? | Directory on disk? | Branch matches? | Result |
| ----------- | -------------------- | ------------------ | --------------- | ------ |
| `.` or absolute | yes | yes | yes | **State 1** — reuse, exit 0, `created=false` |
| `.` or absolute | yes | yes | no (dirty/ahead) | kept untouched; run moves to a fresh branch, exit 0 ([preserving existing work](issue-1565-rerun-preserves-worktree.md)) |
| `.` or absolute | yes | no | — | **State 2** — attach, exit 0 |
| `.` or absolute | no | yes | yes | prune + reuse, exit 0 |
| `.` or absolute | no | yes | no | prune + remove + re-add, exit 0 |
| `.` or absolute | no | no | — | **State 3** — create, exit 0 |

No combination results in exit 128 or an `already exists` abort.

---

## Other setup rules

- A run never uses the caller's checkout as its task worktree. When the target branch is checked out there, step 4 can use a [local alias](issue-1762-caller-branch-worktree-alias.md)
  `<branch>--wt-<n>` tracking `origin/<branch>`. A new alias worktree is created with
  `git worktree add --track -b`, not through `wt_add_idempotent`. An existing
  alias is reused only when it is already checked out at its path; otherwise
  step-04 stops. A concurrent create therefore fails on git's ref lock, stops,
  or reuses the other run's worktree. Nothing is removed.
- If the derived branch holds work, setup moves to a fresh branch or stops without resetting the original.
- Setup checks for foreign worktrees and invokes the [orphan sweep](./issue-840-leak-proof-worktree.md).
- For existing branches and PRs, setup matches the branch ref in `git worktree list --porcelain`.
- The `created=` / `CREATED` output contract and the step's JSON output.
- Branch-name validation via `git check-ref-format` before any path use.

---

## Regression Test

`amplifier-bundle/recipes/tests/test-issue-1121-relative-repo-path.sh` guards
this behavior. It follows the same idioms as
`test-issue-840-worktree-leak-proof.sh` (repo-root discovery, pass/fail
counters, `set -euo pipefail`, `mktemp -d` + trap cleanup, a `build_repo`
helper, and exit codes `0` pass / `1` fail / `2` harness error). It exercises
the real step body extracted from the recipe against a temporary git repo:

**Dynamic scenarios**

1. **Registered + present.** Pre-register and leave on disk a worktree for the
   target branch, then run the step with `repo_path="."`. Asserts the step
   exits `0`, does **not** print `already exists`, and **reuses** the worktree
   (State 1, `created=false`).
2. **Present but unregistered.** Leave a directory on disk for the target
   branch with **no** registration (a stale/partial state). Asserts the guard
   still converges to exit `0` (reuse-if-branch-matches, else remove + re-add),
   never exit `128`.

**Static contract checks**

- (a) step-04 canonicalizes `repo_path` with `pwd -P` after the `cd`.
- (b) the new-branch add path has a prune / existing-directory guard.
- (c) `workflow-worktree.yaml` is still **< 400 lines** (check A10).

Run it directly:

```bash
bash amplifier-bundle/recipes/tests/test-issue-1121-relative-repo-path.sh
# -> exit 0
```

The test is registered in CI (`.github/workflows/ci.yml`) alongside the other
`recipes/tests/*.sh` worktree tests.

---

## Related

- [Leak-Proof, Self-Healing Worktree Setup](./issue-840-leak-proof-worktree.md)
- [Worktree Support](../worktree-support.md)
- [step-03 Idempotency](./step-03-idempotency.md)
