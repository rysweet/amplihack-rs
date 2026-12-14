# Leak-Proof, Self-Healing Worktree Setup (Issue #840)

`default-workflow` worktree setup is now **leak-proof** and **self-healing**.
A failed or aborted run no longer leaves behind an orphaned worktree directory
or branch that blocks future runs, and every subsequent setup best-effort
sweeps orphans left by prior failed runs so re-running always **converges**
(succeeds) instead of erroring.

**Affects:**
- `amplifier-bundle/tools/workflow_worktree_sweep.sh` (new helper)
- `amplifier-bundle/recipes/workflow-worktree.yaml` — `step-04-setup-worktree`

**Closes:** #840

---

## Quick Start

No configuration is required. The behavior is transparent — `step-04-setup-worktree`
sweeps orphaned worktrees before it creates a new one, so a leftover from a prior
failed run is reclaimed automatically on the next run.

```bash
# Run the default workflow as usual. Setup self-heals before creating the worktree.
amplihack recipe run default-workflow \
  -c task_description="Fix issue #1234" \
  -c repo_path="$(pwd)"
```

If a prior run crashed and left `worktrees/feat-issue-1234/` behind with no
unmerged work, the next setup logs:

```
INFO: workflow_worktree_sweep: pruned orphan worktree 'worktrees/feat-issue-1234' (stale, no unmerged commits)
```

and proceeds to create a fresh worktree. **Re-running after a failed run is
always safe** — setup converges to a clean, working worktree.

---

## Problem

Each `default-workflow` run creates an isolated git worktree under
`${REPO_PATH}/worktrees/<branch>` (see [Worktree Support](../worktree-support.md)).
Two gaps caused worktrees and branches to leak:

1. **No cleanup on failure.** When a run failed or was aborted partway through,
   its worktree directory and branch were left registered. The next run that
   resolved the same branch name could collide with the leftover state. The
   characteristic error reported in #840 was:

   ```
   error: cannot delete branch 'feat-issue-1234' used by worktree at
   '/path/to/worktrees/feat-issue-1234'
   ```

2. **No orphan sweep.** Nothing reclaimed worktrees left by *previous* failed
   runs. Over time, `worktrees/` accumulated stale directories and dead
   branches, and a colliding leftover could make a fresh setup error out
   instead of converging.

> **Already solved (context).** The collision *state machine* in
> `step-04-setup-worktree` (reuse-if-clean, reset-hard-if-dirty,
> add-worktree-if-branch-exists-but-worktree-missing, full-create) already
> prevents the exact `git branch -D` error, because `git branch -D` only runs
> when the worktree is absent. See
> [step-04 Re-Prune After Orphan Cleanup](step-04-worktree-reattach-prune.md)
> and [Resilient Worktree Cleanup (#647)](issue-647-resilient-worktree-cleanup.md).
> Issue #840 closes the two remaining gaps above: **cleanup-on-failure** and
> the **orphan sweep**.

---

## Solution

The destructive worktree-lifecycle logic lives in a single self-contained shell
brick, `amplifier-bundle/tools/workflow_worktree_sweep.sh`, so the
`workflow-worktree.yaml` recipe stays strictly under its 400-line brick limit
and no new recipe step is introduced (the
[step inventory contract](#contract--constraints) is untouched).

`step-04-setup-worktree` invokes the helper's `sweep` mode best-effort near the
top of the step. The call is a **subprocess CLI invocation** (not a sourced
function), so a failure inside the helper is isolated to its own process and can
never abort the surrounding setup — even though step-04 runs under
`set -e`. The invocation is guarded so a non-zero exit (or a missing helper) is
swallowed:

```bash
# Inside step-04-setup-worktree (best-effort, isolated subprocess):
bash "${AMPLIHACK_HOME}/amplifier-bundle/tools/workflow_worktree_sweep.sh" \
  sweep "$REPO_PATH" || true
```

If the helper is absent (e.g., a partial install), setup proceeds as a graceful
no-op — consistent with the
[#829 graceful-degradation precedent](issue-647-resilient-worktree-cleanup.md).

```
step-04-setup-worktree
        │
        ▼
  best-effort: workflow_worktree_sweep.sh sweep "$REPO_PATH"   ← NEW (#840)
        │  (graceful no-op if helper missing; never aborts setup)
        ▼
  existing three-state idempotency guard (reuse / reset / create)
        ▼
  worktree ready
```

### Two complementary guarantees

| Mechanism | When it runs | What it does |
| --- | --- | --- |
| **Orphan sweep** (wired) | Start of every `step-04-setup-worktree` | Prunes stale, mergeable orphans left by prior failed runs. This is the active, test-anchored, self-healing leak cleanup. |
| **Cleanup-on-failure** (utility) | Invoked on demand — by an operator, or by a recipe `hooks.on_error` hook | Archives any unique commits, then prunes that run's own worktree + branch. Provided as a reusable helper mode; not auto-invoked by `default-workflow` today. |

The recipe runner executes steps sequentially with abort-on-failure and has no
native `try`/`finally`, so the **orphan sweep at the next setup is the primary,
test-anchored guarantee** that worktrees never permanently leak: an immediate
re-run is absorbed by the existing reuse/reset state machine, and an abandoned
orphan is pruned by the next sweep once it goes stale.

`cleanup_on_failure` is a complementary helper mode for *proactive* teardown.
It is **not currently wired into `default-workflow`** — the runner exposes a
recipe-level `hooks.on_error` mechanism it could be attached to, but auto-tearing
down a failed run's worktree also removes the ability to inspect that run, so the
sweep (with its staleness grace period) is preferred as the default. The mode is
available for operators who want immediate cleanup, and for callers who choose to
wire it via `hooks.on_error`. Either way the archive-before-destroy guard means no
unmerged work is ever lost.

---

## Helper API — `workflow_worktree_sweep.sh`

`amplifier-bundle/tools/workflow_worktree_sweep.sh` is both **sourceable**
(functions) and **CLI-invocable** (subcommands). It is hardened with
`set -euo pipefail` and a sanitized `IFS`, is `shellcheck`-clean, and uses
`--` terminators on all git commands.

### `sweep <repo_path>`

Best-effort reclamation of orphaned worktrees.

```bash
amplifier-bundle/tools/workflow_worktree_sweep.sh sweep "$REPO_PATH"
```

The sweep holds a non-blocking lock on
`<common git dir>/amplihack-worktree-sweep.lock` while it runs. If another
sweep of the same repository holds it, the sweep logs
`INFO: sweep skipped: lock held: <abs path>` and exits `0` without doing
anything else. See [the sweep lock (#2061)](issue-2061-sweep-local-archive.md#sweep-lock).

Algorithm:

1. `git -C "<repo_path>" worktree prune` — clear stale `.git/worktrees/`
   registrations — and add `/worktrees/` to the repository's `info/exclude`,
   so kept task worktrees never show up as untracked files in the main
   checkout (#1494).
2. Enumerate registered worktrees via `git worktree list --porcelain` and
   restrict to entries under `<repo_path>/worktrees/` (realpath
   prefix-containment; symlink / `..` escapes are rejected).
3. For each orphan candidate, remove the worktree directory **and** its branch
   only when **all** are true:
   - **Stale** — directory mtime is older than the staleness threshold
     (default 24h; see [Configuration](#configuration)).
   - **Clean** — `git --no-optional-locks status --porcelain` in the worktree
     is empty: no uncommitted or untracked files (#1560). Ignored files such as
     build output do not count. A status that cannot be read, or a directory
     that is not a worktree root, counts as dirty and is kept.
   - **No unmerged meaningful work** — `git rev-list --count <BASE_REF>..HEAD`
     equals `0` (mirrors the existing cleanliness gate at
     `workflow-worktree.yaml` lines 284/300), or merging the branch into
     `<BASE_REF>` would change nothing (`git merge-tree --write-tree`, git
     2.38+), or a commit on `<BASE_REF>` carries the branch's whole diff (same
     `git patch-id`): its changes landed through a squash or rebase merge, even
     if later commits edited the same lines.

**Exit code is always `0`.** Per-orphan failures are logged (`WARN:`) and never
abort the sweep or the surrounding setup step. This is what makes setup
*converge* after a prior failed run.

### `cleanup_on_failure <repo_path> <branch>`

Proactive teardown for a run that is failing or aborting.

```bash
amplifier-bundle/tools/workflow_worktree_sweep.sh cleanup_on_failure "$REPO_PATH" "$BRANCH_NAME"
```

Algorithm:

1. If `<branch>` has unique commits (`<BASE_REF>..<branch> > 0`) whose changes
   are not already in `<BASE_REF>`, archive them first to the local ref
   `refs/amplihack-archive/<branch>`. Nothing is pushed (#2061). If the ref
   already holds the branch tip, nothing is written.
   **No destructive operation runs until the archive succeeds.**
2. Prune that run's worktree directory and branch — unless the worktree has
   uncommitted or untracked files (#1560), in which case both are kept.
3. If meaningful unmerged work cannot be archived, **skip the prune** and
   log a `WARN:` — the branch/worktree is preserved so no work is lost.

It exits `0`, or `2` when git cannot list the worktrees. In that case it logs
a `WARN:` and archives or removes nothing (#3843).

### Safety invariant (data-loss gate)

> A worktree or branch with **unmerged meaningful commits is never destroyed.**
> The local archive must succeed first; only then may a prune proceed.
> A worktree with **uncommitted or untracked files is never destroyed** (#1560):
> no commit records that work, so no archive can save it.

This gate is enforced in both modes and is covered by the contract test
(see [Tests](#tests)).

### Log prefixes

The helper emits stable, greppable prefixes to **stderr** only:

| Prefix | Meaning |
| --- | --- |
| `INFO: …` | Normal action taken (e.g., orphan pruned, archive written, sweep skipped because the lock is held) |
| `WARN: …` | Best-effort step skipped, per-orphan failure, or sweep running without a lock |

The full list of archive and lock messages is in
[#2061 log messages](issue-2061-sweep-local-archive.md#log-messages).

Logs contain only branch and path names — never diff contents, tokens, or
environment values.

---

## Configuration

| Variable | Default | Purpose |
| --- | --- | --- |
| `AMPLIHACK_WORKTREE_STALE_SECS` | `86400` (24h) | Minimum worktree directory age (seconds) before it is eligible for sweeping. Must match `^[0-9]+$`; any invalid value falls back to the default. Set to `0` for deterministic tests (treat every orphan as stale). |
| `BASE_REF` | resolved by setup | Base ref used for the "no unmerged meaningful work" gate (`BASE_REF..HEAD`). Inherited from the recipe context. |

Example — sweep aggressively in a throwaway CI sandbox:

```bash
AMPLIHACK_WORKTREE_STALE_SECS=0 \
  amplifier-bundle/tools/workflow_worktree_sweep.sh sweep "$REPO_PATH"
```

The staleness gate exists to avoid removing a **concurrent** run's live
worktree; lowering it is only safe when no other run is active.

---

## Examples

### Recover from a prior failed run (convergence)

```bash
# Simulate a leaked worktree + branch from a crashed run.
git -C "$REPO_PATH" worktree add "$REPO_PATH/worktrees/feat-issue-1234" \
  -b feat-issue-1234 main
# (no commits made — the crash left it empty)

# Re-run setup. The sweep prunes the stale, mergeable orphan, then setup
# creates a fresh worktree and exits 0.
amplihack recipe run default-workflow \
  -c task_description="Fix issue #1234" -c repo_path="$REPO_PATH"
# ✓ converges — no "cannot delete branch ... used by worktree" error
```

### Preserve unmerged work (safety gate)

```bash
# A leaked worktree that DOES contain unmerged commits.
git -C "$REPO_PATH/worktrees/feat-issue-9999" commit -am "WIP: real work"

AMPLIHACK_WORKTREE_STALE_SECS=0 \
  amplifier-bundle/tools/workflow_worktree_sweep.sh sweep "$REPO_PATH"
# WARN: workflow_worktree_sweep: skipping 'worktrees/feat-issue-9999'
#       (1 unmerged commit ahead of base) — preserved
# The worktree and branch are left intact.
```

---

## Contract & Constraints

The implementation is bound by two compiled assertions in
`tests/integration/default_workflow_decomposition_test.rs`:

| Assertion | Guarantee |
| --- | --- |
| `every_phase_subrecipe_under_400_lines` | Every phase sub-recipe YAML, including `workflow-worktree.yaml`, stays **strictly under 400 lines**. The sweep logic is extracted to the helper script precisely to honor this. The inline guarded call adds 9 lines, taking `workflow-worktree.yaml` from **354 → 363 lines**, comfortably under the 400-line ceiling. |
| `EXPECTED_STEP_INVENTORY` length + order | The step list and order are unchanged. The sweep is an **inline best-effort call inside the existing `step-04-setup-worktree`** — no new step ID is added. |

Verify the contract:

```bash
cargo test -p amplihack --test integration default_workflow_decomposition::
```

---

## Tests

A shell contract test exercises the helper and the recovery path:

```bash
bash amplifier-bundle/recipes/tests/test-issue-840-worktree-leak-proof.sh
```

It builds a real temporary git repository and asserts:

1. **Convergence** — after a simulated prior failed run leaves a colliding
   worktree + branch, setup recovers and exits `0`.
2. **Orphan prune** — `sweep` removes a stale orphan worktree with no unmerged
   work.
3. **Best-effort** — `sweep` exits `0` even when an individual orphan cannot be
   pruned.
4. **Safety gate** — an orphan with unmerged meaningful commits is **preserved**
   (archived, never destroyed).
5. **Adversarial branch names** — names like `--force-me` or `a/../../etc`
   cannot escape `worktrees/` (realpath prefix-containment, `--` terminators,
   `^[A-Za-z0-9._/-]+$` validation, no leading `-`, no `..`).
6. **Graceful no-op** — setup proceeds when the helper is absent.

The test is wired into `.github/workflows/ci.yml` beside the existing
`default-workflow` recipe contract tests, and the helper is `shellcheck`-ed in
the same job.

---

## Security

- All expansions are double-quoted; no `eval`, no unquoted command
  substitution. Worktrees are parsed only via `git worktree list --porcelain`.
- Branch input is validated against `^[A-Za-z0-9._/-]+$`, rejecting a leading
  `-` and any `..`; git commands use `--` terminators to prevent option/command
  injection.
- `AMPLIHACK_WORKTREE_STALE_SECS` is numeric-validated (`^[0-9]+$`) and never
  `eval`-ed; invalid values fall back to the default.
- Deletions are realpath-scoped strictly to `${REPO_PATH}/worktrees/*`
  registered directories; symlink and `..` escapes are blocked.
- The staleness mtime gate prevents removing a live concurrent worktree.
- The sweep never contacts a remote (#2061): it uses no credentials, never runs
  the `pre-push` hook, and archive refs stay in the local clone. Logs emit only
  branch/path names, never diff contents, remote URLs or environment values.
- The sweep lock is opened in append mode and a symlinked lock path is refused.

---

## Related Documentation

- [Local Worktree Archives and the Sweep Lock (#2061)](issue-2061-sweep-local-archive.md) — Local-only archive refs, the per-repository sweep lock, and how to remove old remote archive refs
- [step-04 Re-Prune After Orphan Cleanup](step-04-worktree-reattach-prune.md) — Three-state idempotency guard and stale-registration prune
- [Resilient Worktree Cleanup (#647)](issue-647-resilient-worktree-cleanup.md) — Late-stage resilient `cd` fallbacks
- [Recipe Resilience](../concepts/recipe-resilience.md) — Branch sanitization, worktree bases, late-stage resilience
- [Troubleshoot Worktree](../howto/troubleshoot-worktree.md) — Worktree debugging
- [Worktree Support](../worktree-support.md) — Feature overview
- [Create Your Own Tools](../CREATE_YOUR_OWN_TOOLS.md) — The `tools/*.sh` helper-brick pattern
