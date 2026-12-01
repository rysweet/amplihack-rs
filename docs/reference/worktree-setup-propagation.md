# worktree_setup Context Propagation — Reference

Complete reference for how the `worktree_setup` context variable propagates through the composable default-workflow recipe chain, from `smart-orchestrator` down to individual phase sub-recipes.

## Contents

- [Background](#background)
- [The propagation chain](#the-propagation-chain)
- [Which recipes declare worktree_setup](#which-recipes-declare-worktree_setup)
- [Which recipes do NOT declare worktree_setup](#which-recipes-do-not-declare-worktree_setup)
- [Related context variable: allow_no_op](#related-context-variable-allow_no_op)
- [How context flows through sub-recipes](#how-context-flows-through-sub-recipes)
- [Shell variable expansion](#shell-variable-expansion)
- [Optional lock while a worktree is set up](#optional-lock-while-a-worktree-is-set-up)
- [Regression test coverage](#regression-test-coverage)
- [Troubleshooting](#troubleshooting)

---

## Background

`workflow-worktree` (step 04 of default-workflow) creates a git worktree and branch for the current task. It outputs a JSON object called `worktree_setup` containing:

| Field | Example value | Purpose |
|-------|---------------|---------|
| `worktree_path` | `/tmp/worktrees/feat-auth-1234` | Absolute path to the created worktree |
| `branch_name` | `feat/add-auth-1234` | Branch name created or reused |
| `is_new_worktree` | `true` | Whether a new worktree was created vs. reattached |

Downstream steps — particularly the `step-08c-work-verifier` / `step-08c-enforce-verdict` pair in `workflow-tdd` (issue #615 — replaced the legacy six-escape-hatch bash hollow-success guard with an agentic verifier) — read `WORKTREE_SETUP_WORKTREE_PATH` so the verifier agent runs inside the worktree where implementation actually happened. Without this variable, the verifier cannot inspect the right working tree and may fall back to `INSUFFICIENT_EVIDENCE`.

---

## The propagation chain

Context must flow through every recipe boundary in the chain. The Rust recipe runner (`recipe-runner-rs`) passes the parent's whole context to an in-process sub-recipe and merges the child's context back when it finishes. A separate `amplihack recipe run` process sees the parent's values only as inherited `RECIPE_VAR_<key>` variables, and a key the child declares replaces the inherited value with its own default (#1561). Declare each key the chain needs, and pass it explicitly in the calling step's `context:` when the value must cross a process boundary; see [How the inputs reach each phase](workflow-delivery-inputs.md#how-the-inputs-reach-each-phase).

```
smart-orchestrator
  └─ smart-execute-routing
       └─ default-workflow          ← declares worktree_setup: ""
            ├─ workflow-prep        ← does NOT declare (runs before worktree creation)
            ├─ workflow-worktree    ← PRODUCES worktree_setup (does not consume it)
            ├─ workflow-design      ← does NOT declare (runs before worktree output is needed)
            ├─ workflow-tdd         ← declares worktree_setup: ""  ← CONSUMER (step-08c work-verifier)
            ├─ workflow-refactor-review  ← declares worktree_setup: ""
            ├─ workflow-precommit-test   ← declares worktree_setup: ""
            ├─ workflow-publish          ← declares worktree_setup: ""
            ├─ workflow-pr-review        ← declares worktree_setup: ""
            └─ workflow-finalize         ← declares worktree_setup: ""
```

The `smart-execute-routing` call sites that invoke `default-workflow` pass `worktree_setup` in their explicit `context:` blocks, ensuring the value threads from the orchestrator level into the workflow.

---

## Which recipes declare worktree_setup

Every post-worktree phase sub-recipe declares both `worktree_setup` and `allow_no_op` in its `context:` block:

| Recipe file | Context declaration |
|-------------|-------------------|
| `default-workflow.yaml` | `worktree_setup: ""` |
| `workflow-tdd.yaml` | `worktree_setup: ""` |
| `workflow-refactor-review.yaml` | `worktree_setup: ""` |
| `workflow-precommit-test.yaml` | `worktree_setup: ""` |
| `workflow-publish.yaml` | `worktree_setup: ""` |
| `workflow-pr-review.yaml` | `worktree_setup: ""` |
| `workflow-finalize.yaml` | `worktree_setup: ""` |

The empty-string default is intentional. Bash `${VAR:?msg}` and `${VAR:+alt}` guards in shell steps correctly detect an empty string as "not yet set," providing safety when a sub-recipe runs before `workflow-worktree` has executed (which should not happen in normal flow, but is defensive).

---

## Which recipes do NOT declare worktree_setup

| Recipe file | Reason |
|-------------|--------|
| `workflow-prep.yaml` | Runs before worktree creation (steps 00–03b). `worktree_setup` does not exist yet. |
| `workflow-design.yaml` | Runs before worktree creation (steps 05–06d). Same reason. |
| `workflow-worktree.yaml` | Produces `worktree_setup` as output. Does not consume it. |

---

## Related context variable: allow_no_op

`allow_no_op` controls the `step-08c-enforce-verdict` fast-path opt-out in `workflow-tdd` (issue #615). When `true`, the enforcer treats the step as `WORK_VERIFIED` without parsing the verifier's verdict — used for orchestration, docs-only, or audit tasks that legitimately produce no working-tree edits.

| Value | Behavior |
|-------|----------|
| `false` (default) | step-08c runs the agentic work-verifier and enforces its verdict |
| `true` | step-08c-enforce-verdict short-circuits to exit 0 (orchestration / docs-only / audit / meta) |

`allow_no_op` is declared alongside `worktree_setup` in every post-worktree sub-recipe. The smart-classify-route step in `smart-orchestrator` sets it to `true` when the task classification permits no working-tree edits.

---

## How context flows through sub-recipes

The recipe runner's `_execute_sub_recipe()` method merges context as follows:

1. The parent recipe's accumulated context (all declared keys + outputs from completed steps) forms the base.
2. The child recipe's `context:` block declares which keys it accepts and their defaults.
3. For each key the child declares, if the parent has a value for that key, the parent's value overwrites the child's default.
4. Keys the child does NOT declare are not passed through — they are invisible to the child.

This is why every consuming sub-recipe must explicitly declare `worktree_setup` and `allow_no_op`. Without the declaration, the recipe runner silently drops the value at the boundary.

---

## Shell variable expansion

Inside shell steps, `worktree_setup` is a JSON object in
`RECIPE_VAR_worktree_setup`. The runner sets no upper-case alias for an
object, and it writes nested `RECIPE_VAR_worktree_setup__<field>` names only
for the fields the current object has, so neither a bare
`WORKTREE_SETUP_WORKTREE_PATH` nor a nested name is read; either can hold a
parent run's value.

| JSON path | Read with | Example value |
|-----------|-----------|---------------|
| `worktree_setup.worktree_path` | [`worktree_setup_path.sh <step-label>`](../../amplifier-bundle/tools/worktree_setup_path.sh) | `/tmp/worktrees/feat-auth-1234` |
| `worktree_setup.branch_name` | `rv_field worktree_setup branch_name` ([`recipe_var.sh`](../../amplifier-bundle/tools/recipe_var.sh)) | `feat/add-auth-1234` |

`worktree_setup_path.sh` prints the path only when it is a resolved worktree
root, and otherwise exits non-zero; each step assigns the result to a local
`WORKTREE_SETUP_WORKTREE_PATH` and decides what a failure means (see the
tool's header and
[Step outputs ignore inherited bare variables](auto-drive-to-merge.md#step-outputs-ignore-inherited-bare-variables)).

### Directory access tiers

Not all steps that consume the worktree path treat a missing
directory the same way. Steps are classified into three tiers:

| Tier | Steps | Guard pattern | Missing directory behavior |
|------|-------|---------------|---------------------------|
| **Hard-fail** | 15, 16, 18c | `cd "${WORKTREE_SETUP_WORKTREE_PATH:?…}"` | Recipe aborts (`:?` expansion errors on unset/null variable) |
| **Resilient** | 19c, 21 | `if [ -d "${WORKTREE_SETUP_WORKTREE_PATH:-}" ]; then cd …; elif [ -d "${REPO_PATH:-}" ]; then cd …; fi` | Falls back to `REPO_PATH` then `$(pwd)`, emits WARNING to stderr |
| **Skip** | 20a, 20b | `if [ -z "$wt" ] \|\| [ ! -d "$wt" ]; then echo "WARNING: …" >&2; exit 0; fi; cd "$wt"` | Also skips when the path is not the top of a linked worktree. Emits WARNING to stderr and exits `0`; never runs in `REPO_PATH` |

Hard-fail steps need worktree files to perform their work (review, verdict
enforcement). Resilient steps perform read-only verification that functions
from any directory inside the repository. Skip steps stage, commit, or clean
up, and `REPO_PATH` is the launch checkout, so they run in the task worktree or
not at all (issue #1528).

See [Issue #647 — Resilient Worktree Cleanup](../recipes/issue-647-resilient-worktree-cleanup.md)
for the full rationale and fallback chain specification.

---

## Optional lock while a worktree is set up

A host can run a periodic cleanup of build output, such as Cargo `target`
folders inside git worktrees, that removes a folder only when every process
able to write it takes a shared lock first. To let such a cleanup exclude a
worktree that is being created or reused, set `AMPLIHACK_WORKTREE_LOCK_FILE`
to the path of the host's lock file (issue #3507):

```sh
export AMPLIHACK_WORKTREE_LOCK_FILE=/var/lock/build-output.lock
```

With the variable set and not empty:

- `workflow-worktree` step-04 takes a blocking shared `flock` on the file
  before it inspects, creates or reuses the worktree, and holds it until the
  step ends. The step ends as soon as the worktree is ready: on the right
  branch, with its upstream, runtime root and host inputs set up, and its
  JSON printed. A step that stops on an error releases the lock as it exits.
- `autodrive_pr_worktree.sh resolve` takes the same lock before it reads the
  worktree list, and releases it once the worktree is reused or created and
  verified, just before it prints the path.
- `consensus-issue-worktree` step3 is an agent step. Its prompt asks the agent
  to run the setup commands through
  `workflow_worktree_lock.sh run -- bash <file>`. No test covers this path.
- A busy lock is waited for with one blocking call. It is not skipped,
  retried or timed out.
- The file is opened read-only. It is never created, truncated or removed,
  and the path is used exactly as given. The host creates it.
- When the file cannot be opened, or `flock` is not on `PATH`, the step stops
  with an error that gives the variable's name and the path, and no worktree
  is created or changed.

With the variable unset or empty, no file is opened, `flock` is not looked up
and the steps behave as before.

The lock needs util-linux `flock`, so the setting is supported on Linux only.
On macOS, setting it makes the steps stop with the error above.

The lock does not cover build commands that run inside the worktree after it
is ready; a host covers those with its own wrapper. A child process started
while the lock is held inherits its descriptor, so a git process that
detaches itself (auto gc or maintenance) can keep the shared lock after the
step ends. The cleanup then waits longer; it never removes output it should
not.

The helper is `amplifier-bundle/tools/workflow_worktree_lock.sh`. The tests
are in `tests/integration/issue_3507_worktree_lock_test.rs`.

---

## Regression test coverage

`TestWorktreeSetupPropagation479` in `amplifier-bundle/tools/test_default_workflow_fixes.py` validates the propagation chain with four test methods:

| Test | Assertion |
|------|-----------|
| `test_post_worktree_sub_recipes_declare_worktree_setup` | All 6 post-worktree sub-recipes declare `worktree_setup` in their context |
| `test_post_worktree_sub_recipes_declare_allow_no_op` | All 6 post-worktree sub-recipes declare `allow_no_op` in their context |
| `test_default_workflow_declares_worktree_setup` | `default-workflow.yaml` itself declares `worktree_setup` in context (regression guard) |
| `test_smart_execute_routing_forwards_worktree_setup` | All `default-workflow` call sites in `smart-execute-routing.yaml` include `worktree_setup` in their context blocks |

These tests load the YAML files directly and parse the `context:` sections, catching any future regression where a context declaration is accidentally removed.

---

## Troubleshooting

**Error: `WORKTREE_SETUP_WORKTREE_PATH: ... requires worktree_setup.worktree_path...`** (legacy step-08c bash guard, removed by issue #615)

If you still see this error from a stale build, upgrade. In the agentic
verifier, missing worktree path manifests as the verifier reporting
`INSUFFICIENT_EVIDENCE` instead. The underlying cause is the same: a
sub-recipe in the chain is missing the `worktree_setup` context declaration. Check:

1. The sub-recipe's `context:` block includes `worktree_setup: ""`.
2. The parent recipe's call site passes `worktree_setup` in its context.
3. The `default-workflow.yaml` context block includes `worktree_setup: ""`.

Run the regression tests to identify the gap:

```sh
python -m pytest amplifier-bundle/tools/test_default_workflow_fixes.py::TestWorktreeSetupPropagation479 -v
```

## See also

- [Recipe Executor Environment](./recipe-executor-environment.md) — Context augmentation for shell and agent steps
- [step-04-setup-worktree](./recipe-step-04-worktree-reattach-prune.md) — Worktree creation and reattach semantics
- [Git Worktree Support](../concepts/worktree-support.md) — Runtime directory resolution for worktrees
- [Recipe Execution Flow](../concepts/recipe-execution-flow.md) — How recipes are loaded and executed
- [Smart-Orchestrator Recovery](../concepts/smart-orchestrator-recovery.md) — Hollow-success detection and the no-op guard
- [Issue #647 — Resilient Worktree Cleanup](../recipes/issue-647-resilient-worktree-cleanup.md) — Late-stage fallback chain for missing worktree directories
