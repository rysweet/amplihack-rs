# Recipe Resilience: Branch Sanitization, Worktree Bases & Publish Safety

This guide covers three parts of recipe execution.

1. **Branch Name Sanitization** — `default-workflow` step 4
   produces valid git branch names from any `task_description`, including
   multi-line prompts and strings with special characters.
2. **Sub-Recipe Agentic Recovery** — when a sub-recipe opts into recovery,
   the runner invokes an agent recovery step before raising a hard error, giving
   the workflow a chance to self-heal.
3. **Default Workflow Reliability** — `workflow-worktree` resolves non-`main`
   remote bases, and `workflow-publish` checks for an existing pull request
   before creating one.

---

## Branch Name Sanitization

### Problem

`step-04-setup-worktree` in `amplifier-bundle/recipes/workflow-worktree.yaml`
creates a git worktree using a branch name derived from `task_description`.
A raw task description copied from an issue or commit message can contain
newlines. Git rejects branch names containing newlines.

```
fatal: 'fix login bug\nwith oauth' is not a valid branch name
```

### Sanitization pipeline

For a derived name, step 4 reads `TASK_DESCRIPTION` as data. Quoting the
variable keeps shell syntax in the description from becoming a command.

1. Lowercase the first 65,536 characters and discard words containing
   `/`, `\` or `@` to keep paths and addresses out of the branch name.
2. Separate alphanumeric words with hyphens and remove a leading issue
   number that matches the task.
3. Skip words longer than 20 characters. Stop before the next whole word
   would take the slug past 24 characters. Use the numeric `cksum` of the
   task description if no words remain.

For example, `Fix login bug` and `Fix login\nbug` with a newline both give
`fix-login-bug`. The default branch format is `feat/issue-{number}-{slug}`.

### Fallback behavior

An explicit branch name takes precedence over the derived name. If
`git check-ref-format --branch` rejects the proposed new branch, the recipe
warns and uses `feat/task-unnamed-<timestamp>`. See
[Branch Name Generation](features/branch-name-generation.md) for collision handling.

---

## Default Workflow Reliability

### Worktree Base Selection

For a new branch without an explicit base, `workflow-worktree` checks these refs in order.

1. `origin/HEAD`
2. `origin/master`
3. `origin/develop`

`origin/HEAD` is resolved through Git and accepted only when its symbolic target
verifies as a remote-tracking ref under `refs/remotes/origin/`. That target may
be `origin/main`, `origin/master`, `origin/develop`, or another remote default
branch configured by the repository. If `origin/HEAD` is missing or invalid, the
workflow tries `git remote set-head origin -a` before checking the fallbacks.

The first valid ref is used as `BASE_REF`. The corresponding branch name is used
anywhere the workflow needs a human-readable base branch label. `origin/main` need not exist.

| Repository state                               | Base selected     | Outcome                                  |
| ---------------------------------------------- | ----------------- | ---------------------------------------- |
| remote default is `main`                       | `origin/main`     | Uses the remote default branch.         |
| remote default is `master`                     | `origin/master`   | Workflow runs without manual overrides.  |
| other default via `origin/HEAD`                | `origin/<branch>` | Uses Git-verified remote default branch. |
| no `origin/HEAD`, but `origin/master`          | `origin/master`   | Fallback supports older/local clones.    |
| no `origin/HEAD`/`master`, has develop         | `origin/develop`  | Fallback supports develop-first repos.   |
| none of the supported base sources exists      | none              | Step fails closed with a clear message.  |

The selected base is used consistently for:

- creating new workflow branches with `git worktree add ... -b ... "$BASE_REF"`
- checking whether an existing branch was based on the expected remote branch
- logs and diagnostics that explain which base was selected

The workflow does not fall back to a local branch, an unqualified branch name, a
missing remote bootstrap mode, or an attacker-controlled context value.

### Publish and Pull-Request Execution

The publish helper looks for a pull request before creating one. For a new
GitHub draft it calls `gh pr create --draft` with a title and a body file.
The shared retry helper runs each attempt under `timeout 60`. If creation
fails, publication reports `FAILED_PR_CREATE` with the command diagnostic.
For Azure Repos, the helper uses `az repos pr list` and `az repos pr create`.

The command timeout is separate from the recipe runner's `--step-timeout`
option. For example, this command warns that the requested 30-minute
step limit has no effect.

```bash
amplihack recipe run default-workflow \
  -c task_description="Fix issue #1234" \
  --step-timeout 1800
```

### Optional Design Specification Context

The publish helper builds the pull request body from branch changes and
available validation evidence. It does not require `design_spec` or
`DESIGN_SPEC`, so an absent design specification cannot cause an unbound
variable error under `set -u`.

---

## Sub-Recipe Agentic Recovery

### Problem

A transient failure in a sub-recipe can interrupt the parent workflow even
when an agent can finish the remaining work.

### Solution: Recovery Agent Dispatch

On sub-recipe failure, `_execute_sub_recipe()` invokes
`_attempt_agent_recovery()` before raising. The recovery agent receives full
failure context and can either complete the work or confirm that the failure is
unrecoverable.

#### Recovery Flow

```
sub-recipe fails
    │
    ▼
_attempt_agent_recovery()
    │
    ├─ adapter is None ──────────────────────► return None (no recovery possible)
    │
    ├─ adapter.execute_agent_step() raises ──► return None (log warning)
    │
    ├─ response is empty ────────────────────► return None
    │
    ├─ response contains "UNRECOVERABLE" ────► return None (log warning)
    │
    └─ response is non-empty ────────────────► return recovery_output
         │
         ▼
_execute_sub_recipe():
    ├─ recovery_output is not None ──────────► return recovery_output (success)
    └─ recovery_output is None ──────────────► raise StepExecutionError
```

#### Recovery Prompt

The recovery agent receives a structured prompt containing:

- Sub-recipe name
- Names of the failed steps
- Original error message
- First 500 characters of partial outputs from the failed run
- A redacted summary of the current recipe context (up to 20 keys × 80 chars)

Example prompt skeleton:

```
A sub-recipe execution failed and requires your assessment.

Sub-recipe: build-and-test
Failed steps: step-03-run-tests
Error: Sub-recipe 'build-and-test' failed
Partial outputs (first 500 chars):
...

Please assess whether this failure is recoverable:
1. If you can complete the work that the sub-recipe was supposed to do,
   do so now and provide the result.
2. If the failure is not recoverable (missing prerequisites,
   unresolvable conflicts, etc.), respond with 'UNRECOVERABLE: <reason>'.

Current context summary:
  issue_number: 42
  task_description: fix authentication bug
  api_key: [REDACTED]
```

#### Signaling Unrecoverable Failures

The recovery agent signals an unrecoverable failure by including the token
`UNRECOVERABLE` anywhere in its response (case-insensitive):

```
UNRECOVERABLE: the test environment requires Docker which is not installed
```

Any other non-empty response is treated as a successful recovery and returned
to the parent workflow as the step output.

### API Reference

#### `RecipeRunner._execute_sub_recipe(step, ctx) -> str`

Executes a sub-recipe step. On failure, attempts agent recovery before raising.

**Returns:** Output string from the sub-recipe (or recovery agent on recovery).

**Raises:** `StepExecutionError` if:

- Recursion depth exceeds `MAX_RECIPE_DEPTH`
- The `recipe` field is missing or the recipe file is not found
- Both the sub-recipe and the recovery agent fail

#### `RecipeRunner._attempt_agent_recovery(step, ctx, sub_recipe_name, error_message, failed_step_names, partial_outputs) -> str | None`

Builds a recovery prompt and dispatches to `adapter.execute_agent_step()`.

**Parameters:**

| Parameter           | Type            | Description                                                                                          |
| ------------------- | --------------- | ---------------------------------------------------------------------------------------------------- |
| `step`              | `Step`          | The recipe step that triggered the sub-recipe                                                        |
| `ctx`               | `RecipeContext` | Current recipe execution context                                                                     |
| `sub_recipe_name`   | `str`           | Name of the failed sub-recipe                                                                        |
| `error_message`     | `str`           | Error message from the original failure                                                              |
| `failed_step_names` | `list[str]`     | Names of the failed steps; joined to a comma-separated string internally before prompt construction  |
| `partial_outputs`   | `str`           | Raw partial output from the failed run; truncated to 500 chars internally before prompt construction |

**Returns:** Agent output string on successful recovery, `None` otherwise.

**Never raises.** All adapter exceptions are caught and logged at `WARNING`
level so the caller can decide how to handle the `None` return.

#### `RecipeRunner._summarise_context(ctx) -> str`

Produces a redacted, human-readable summary of the recipe context for inclusion
in recovery prompts.

- Caps at 20 keys (remaining keys silently omitted)
- Truncates each value preview to 80 characters
- Redacts keys whose names contain `token`, `secret`, `password`, or `key`
  (case-insensitive substring match)

### Working Directory Resolution

The recovery agent step uses the same working directory as the step that
triggered the sub-recipe:

1. `step.working_dir` if set
2. `runner.working_dir` otherwise

### Logging

| Event                                 | Level     | Message                                                                              |
| ------------------------------------- | --------- | ------------------------------------------------------------------------------------ |
| Sub-recipe failure, recovery starting | `WARNING` | `"Sub-recipe '{name}' failed (step '{steps}'). Attempting agent recovery."`          |
| Recovery prompt constructed           | `DEBUG`   | `"Recovery prompt for sub-recipe '{name}': {prompt}"`                                |
| Recovery succeeded                    | `INFO`    | `"Agent recovery succeeded for sub-recipe '{name}' (step '{step_id}')"`              |
| No adapter configured                 | `WARNING` | `"Cannot attempt agent recovery: no adapter configured"`                             |
| Adapter raised during recovery        | `WARNING` | `"Agent recovery invocation failed for sub-recipe '{name}': {exc}"`                  |
| Empty recovery response               | `WARNING` | `"Agent recovery returned empty output for sub-recipe '{name}'"`                     |
| UNRECOVERABLE signal                  | `WARNING` | `"Agent recovery reported unrecoverable failure for sub-recipe '{name}': {preview}"` |

Recovery prompts are logged at `DEBUG` level only — not `INFO` — to avoid
partial output content (which may be sensitive) appearing in standard logs.

### Security Notes

- `partial_outputs` is truncated to 500 characters inside
  `_attempt_agent_recovery` before prompt construction, regardless of how much
  raw output the caller passes in, so attacker-influenced content cannot
  exceed the budget.
- Context keys matching sensitive patterns are redacted in `_summarise_context`.
- The recovery agent uses the adapter's credentials.

---

## Configuration

Branch name sanitization runs automatically.

To disable recovery for a specific sub-recipe step (not currently supported
via YAML), set `adapter=None` when constructing `RecipeRunner`.

---

## Testing

- `tests/issue_1426_branch_name_not_prose.sh` checks derived names and branch reuse.
- `tests/integration/workflow_publish_resilience.rs` checks branch state and GitHub retries.
- `tests/integration/workflow_publish_azdo_contract_test.rs` covers Azure Repos publication.
