# Ancestry-Aware Step 15 Publish

**`workflow-publish` step 15 integrates with its upstream by branch ancestry — fast-forward when it can, fail closed when histories diverge — and never blind-rebases already-integrated commits.**

> [Home](../index.md) > [Features](README.md) > Ancestry-Aware Step 15 Publish

## Quick Navigation

- [What This Feature Does](#what-this-feature-does)
- [Behavior](#behavior)
- [Structured Divergence Evidence](#structured-divergence-evidence)
- [Brick-Rule Compliance](#brick-rule-compliance)
- [Verification](#verification)
- [Related Docs](#related-docs)

---

## What This Feature Does

`step-15-commit-push` in `amplifier-bundle/recipes/workflow-publish.yaml` is the
publish phase's commit-and-push step. Blindly rebasing onto a diverged upstream can replay integrated commits, cause add/add conflicts and rewrite tested commits.

This feature makes step 15 **ancestry-aware**. It refreshes the upstream ref and
then decides what to do by comparing histories, never replaying already-integrated
history:

- **Fast-forwardable** (`behind == 0`, `ahead > 0`) → push directly, preserving the
  exact tested commit identities. No history rewrite.
- **Already published** (`ahead == 0`) → report `already-pushed` and exit cleanly.
- **Diverged** (`ahead > 0` **and** `behind > 0`) → **fail closed** with structured
  merge-base / ahead / behind evidence and require an explicit merge or rebase
  decision. The step never auto-rebases divergent history.

---

## Behavior

Step 15 evaluates the branch against its configured upstream (`@{u}`) and selects
exactly one outcome:

| Condition (relative to `@{u}`) | Outcome | Exit | Emitted marker |
| ------------------------------ | ------- | ---- | -------------- |
| No upstream tracking branch, `origin` present | First push with `-u origin HEAD:<branch>`, which publishes the branch and sets its upstream | `0` | `"pushed":"true"` |
| No upstream tracking branch and no `origin` remote, or a detached HEAD | Skip push | `0` | `reason="no-upstream"` |
| `ahead == 0` after fetch | Nothing to push | `0` | `reason="already-pushed"` |
| `behind == 0`, `ahead > 0` | Fast-forward push | `0` | `"pushed":"true"` |
| `ahead > 0` **and** `behind > 0` | Fail closed (no rebase) | `1` | `reason="diverged-upstream: …"` |

Key invariants:

- **Commit identity is preserved on the fast-forward path.** `HEAD` is unchanged
  before and after the push, and `origin/<branch>` fast-forwards to the local
  `HEAD`. No `git rebase` is ever run for a fast-forwardable branch.
- **Divergence fails closed.** On divergence the working tree and `HEAD` are left
  untouched — no rewrite, no conflict markers, no partial push. The operator must
  point the branch at its intended PR base and fast-forward, or make an explicit
  rebase decision.
- **Fetch failures are non-fatal.** If `git fetch origin` fails before the ancestry
  check, the step warns and proceeds using cached upstream state rather than
  aborting the publish.
- **Push and fetch output is redacted.** Fetch and push stderr pass through
  `redact_sensitive_file` before being emitted, so tokens never leak into the
  publish log.

---

## Structured Divergence Evidence

When step 15 refuses to rebase a divergent history it emits machine-parseable
ancestry evidence to **stderr** so operators and reviewers can diagnose the base
mismatch without re-deriving it:

```text
ERROR: step-15 refuses to rebase divergent history onto upstream 'origin/feature' (issue #978).
  ancestry: ahead=1 behind=1 merge_base=<sha> head=<sha> upstream=origin/feature
  Auto-rebasing would replay already-integrated commits and create add/add conflicts.
  Point the branch at its intended PR base and fast-forward, or make an explicit rebase decision.
```

The result record on stdout reports the non-success outcome. It is emitted by
`_emit_commit_result` via `jq -nc`, so every field is always present in the
order `pushed, sha, branch, reason`:

```json
{"pushed":"false","sha":"","branch":"feature","reason":"diverged-upstream: ahead=1 behind=1 merge_base=<sha> upstream=origin/feature"}
```

These markers are contract strings. The following substrings are guaranteed and
must not change without updating the regression tests that pin them:

- `refuses to rebase divergent history`
- `issue #978`
- `ahead=`, `behind=`, `merge_base=`
- `"pushed":"true"` on the fast-forward path
- `"reason":"diverged-upstream"` (or `"pushed":"false"`) on divergence

---

## Brick-Rule Compliance

Every phase sub-recipe in `default-workflow` is a **brick**: it must stay under
**400 physical lines**. This limit is enforced by the
`every_phase_subrecipe_under_400_lines` integration test, which counts the lines
of each recipe in `PHASE_RECIPES` plus `default-workflow` and fails any whose
`lines >= BRICK_LIMIT` (`BRICK_LIMIT = 400`). `workflow-publish` is one of the
guarded `PHASE_RECIPES`, so a compliant recipe is at most **399 lines**.

---

## Verification

Run the size guard and both ancestry regression pins:

```bash
# Brick-rule guard — every phase recipe (incl. workflow-publish) < 400 lines
cargo nextest run -p amplihack every_phase_subrecipe_under_400_lines

# Ancestry behavior
cargo nextest run -p amplihack \
  step15_fast_forwards_ahead_branch_without_rebase \
  step15_fails_closed_on_divergent_upstream_instead_of_rebasing
```

Expected results

- `every_phase_subrecipe_under_400_lines` checks that the recipe has at most 399 lines.
- `step15_fast_forwards_ahead_branch_without_rebase` — the branch publishes,
  `"pushed":"true"` is emitted, `HEAD` is unchanged, `origin/<branch>` matches the
  local `HEAD`, and no `Rebasing` appears in stderr.
- `step15_fails_closed_on_divergent_upstream_instead_of_rebasing` — the step exits
  non-zero, emits the `refuses to rebase divergent history` message
  with `ahead=`/`behind=`/`merge_base=` evidence, reports no successful push, and
  leaves `HEAD` and the working tree untouched.

---

## Related Docs

- [Publish Workflow: Classification-Driven Commit Prefix & Version Bump](../WORKFLOW_PUBLISH_VERSIONING.md) — how the publish phase derives commit prefix and version bump.
- [Workflow Execution Guardrails](workflow-execution-guardrails.md) — canonical execution roots and GitHub identity checks for recipe-driven runs.
- [Workflow-Owned PR Recovery Readiness](pr-recovery-readiness.md) — recovering and finalizing existing PRs through `default-workflow`.
