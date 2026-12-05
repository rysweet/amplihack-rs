# Recipe Runner

A code-enforced workflow execution engine that reads declarative YAML recipe files and executes them step-by-step using AI agents. Unlike prompt-based workflow instructions that models can interpret loosely or skip, the Recipe Runner controls the execution loop in compiled code — making it physically impossible to skip steps.

**Standalone repo & docs**: [github.com/rysweet/amplihack-recipe-runner](https://github.com/rysweet/amplihack-rs-recipe-runner) · [rysweet.github.io/amplihack-recipe-runner](https://rysweet.github.io/amplihack-recipe-runner/)

## Engine

The recipe runner uses the Rust engine (`recipe-runner-rs`). Set `RECIPE_RUNNER_RS_PATH` to override the binary location:

```bash
# Install the Rust binary
cargo install --git https://github.com/rysweet/amplihack-rs-recipe-runner

# Or set path explicitly
export RECIPE_RUNNER_RS_PATH=/path/to/recipe-runner-rs
```

The Rust binary is automatically installed during `amplihack install` if `cargo` is available. To check or manually trigger installation:

```bash
# Verify the Rust recipe runner is available
amplihack recipe run --help

# Install if missing
cargo install --git https://github.com/rysweet/amplihack-rs-recipe-runner
```

## Engine Features

The Rust engine supports the full feature set:

| Feature                     | Supported |
| --------------------------- | --------- |
| `parallel_group`            | ✅        |
| `continue_on_error`         | ✅        |
| `when_tags`                 | ✅        |
| `hooks` (pre/post/on_error) | ✅        |
| `extends` (inheritance)     | ✅        |
| `recursion` config          | ✅        |

Set `RECIPE_RUNNER_ENGINE=rust` to use the full feature set.

## Environment Variables

| Variable                        | Default       | Description                                   |
| ------------------------------- | ------------- | --------------------------------------------- |
| `RECIPE_RUNNER_ENGINE`          | (auto-detect) | Engine selection: `rust`, `python`, or unset  |
| `RECIPE_RUNNER_RS_PATH`         | (auto)        | Custom path to Rust binary                    |
| `RECIPE_RUNNER_RUN_TIMEOUT`     | 3600          | Recipe execution timeout (seconds)            |
| `RUST_LOG`                      | (unset)       | Rust binary log level (e.g., `debug`, `info`) |

## Contents

- [Why It Exists](#why-it-exists)
- [Quick Start](#quick-start)
- [Recipe YAML Format](#recipe-yaml-format)
- [SDK Adapters](#sdk-adapters)
- [Available Recipes](#available-recipes)
- [Choosing between quick-change, auto-drive-light and auto-drive-to-merge](#choosing-between-quick-change-auto-drive-light-and-auto-drive-to-merge)
- [Creating Custom Recipes](#creating-custom-recipes)
- [Integration with Amplihack](#integration-with-amplihack)
- [UltraThink Recipe Runner Integration](./RECIPE_RUNNER_ULTRATHINK_INTEGRATION.md) - How ultrathink uses Recipe Runner for code-enforced workflow execution

## Documentation

Complete documentation for using the Recipe Runner:

- **[Recipe CLI Quick Reference](quick-reference.md)** - One-page cheat sheet (start here for quick lookup)
- **[Recipe CLI Commands How-To](../howto/recipe-cli-commands.md)** - Task-oriented guide for using recipe commands
- **[Correlate Recipe Runs with Logs](../howto/correlate-recipe-runs.md)** - Match terminal output, JSON results, child PIDs, and log paths by run ID
- **[Recipe CLI Reference](../reference/recipe-cli-reference.md)** - Complete command-line reference with all options and exit codes
- **[Recipe Run Correlation Reference](../reference/recipe-run-correlation.md)** - Stable run IDs, log pointer schema, and result fields
- **[Recipe Context Environment Export](../reference/recipe-context-environment.md)** - How context variables reach bash steps as environment variables (`$TASK_DESCRIPTION`, `$REPO_PATH`), the reserved-name denylist, and precedence
- **[Tutorial: Propagate Recipe Context to Bash Steps](../tutorials/recipe-context-env-propagation.md)** - Hands-on walkthrough for top-level, nested, and skipped keys
- **[Recipe Run Failure Cleanup](../RECIPE_RUN_FAILURE_CLEANUP.md)** - Deterministic descendant teardown, the fail-closed recursion-depth guard (`AMPLIHACK_SESSION_DEPTH` / `AMPLIHACK_MAX_DEPTH`), and caller git-state (`core.bare`) restoration on terminal failure (issue #964)
- **[Recipe CLI Examples](cli-examples.md)** - Real-world usage scenarios (development, testing, CI/CD, team workflows)
- **[Workflow Provider Abstraction](../features/workflow-provider-abstraction.md)** - Provider-neutral tracking, change requests, terminal state, and stale cleanup through typed helpers
- **[Recipe Simulation Reference](../reference/workflow-simulation.md)** - Deterministic fake-provider, fake-tool, and fake-agent simulation for recipe regression coverage
- **[Step 03 Host-Aware Tracking Idempotency](../reference/recipe-step-03-idempotency.md)** - GitHub issue, Azure Boards work-item, and local tracking reuse/create contract
- **[Tracking Issue Selection (#1595)](../reference/workflow-tracking-issue-selection.md)** - Explicit `issue_number`, marked and bare task-text references, and open-issue validation on GitHub
- **[Default Workflow Step 13 Validation](../reference/default-workflow-step-13-validation.md)** - Toolchain-aware outside-in local validation contract for the pre-commit gate
- **[Step Outputs Ignore Inherited Bare Variables (#1561)](../reference/auto-drive-to-merge.md#step-outputs-ignore-inherited-bare-variables)** - The autodrive and workflow phase recipes read a step value only as `RECIPE_VAR_<key>`, and an object field only from that key's JSON; set a value with `-c <key>=<value>`. `NO_MERGE` is the one bare override, and it can only stop a merge
- **[Workflow Terminal-State Reference](../reference/workflow-terminal-state.md)** - Target contract for development workflow completion evidence, no-op states, routed failure propagation, and `workflow_final_status.sh` API
- **[How to Diagnose Workflow Terminal-State Failures](../howto/diagnose-workflow-terminal-state.md)** - Recovery guide for missing terminal evidence after planning, analysis, design, or worktree-only execution
- **[Tutorial: Workflow Terminal-State Closure](../tutorials/workflow-terminal-state-closure.md)** - Walk through successful evidence, planning-only failure, and rerun behavior
- **[Scoped Workflow Closure](../reference/scoped-workflow-closure.md)** - Persisted PR, process, and workstream ownership contract for default-workflow closure
- **[Leak-Proof, Self-Healing Worktree Setup (#840)](issue-840-leak-proof-worktree.md)** - Orphan-worktree sweep and cleanup-on-failure for `step-04-setup-worktree`, with the `workflow_worktree_sweep.sh` helper API, the data-loss safety gate, and `AMPLIHACK_WORKTREE_STALE_SECS` configuration
- **[Local Worktree Archives and the Sweep Lock (#2061)](issue-2061-sweep-local-archive.md)** - The step-4 orphan sweep keeps `refs/amplihack-archive/*` in the local clone, never pushes or runs the `pre-push` hook, and skips when another sweep of the same repository holds its lock
- **[Relative-Path-Safe, Idempotent Worktree Setup (#1121)](issue-1121-relative-repo-path.md)** - Canonicalizes `repo_path` (`pwd -P`) and routes every `git worktree add` through a guarded `wt_add_idempotent` helper so `step-04-setup-worktree` reuses an already-present worktree instead of hard-failing with `already exists` (exit 128) under a relative `repo_path`
- **[Re-runs Never Destroy an Existing Worktree's Work (#1565, #1626)](issue-1565-rerun-preserves-worktree.md)** - `step-04-setup-worktree` and consensus `step3-setup-worktree` keep a dirty or ahead branch and worktree untouched and move the re-run to a fresh branch via `workflow_worktree_deconflict.sh resolve --base`; how to continue the kept branch with `existing_branch`
- **[Caller Branch Worktree Alias (#1762)](issue-1762-caller-branch-worktree-alias.md)** - When the target branch is checked out in the caller's clone, `step-04-setup-worktree` creates the task worktree on a local alias branch `<branch>--wt-<n>` tracking `origin/<branch>`, and later steps push with `git push origin HEAD:<branch>` and look the PR up by `<branch>`; covers the three stops (uncommitted changes, branch not on origin, unpushed commits), the default-branch exclusion and the `workflow_remote_branch.sh` resolver

## Why It Exists

Models frequently skip workflow steps when enforcement is purely prompt-based. A markdown file that says "you MUST follow all 22 steps" still relies on the model choosing to comply. The Recipe Runner moves enforcement from prompts to compiled code — a deterministic loop iterates over each step and calls the agent SDK, so the model never decides which step to run next.

**Prompt-based enforcement (before)**:

```markdown
## Step 7: Write Failing Tests

You MUST write tests before implementation. Do NOT skip this step.
```

The model can read this instruction and still jump to implementation.

**Code-enforced execution (after)**:

```
for step in recipe.steps:
    result = adapter.run(step.agent, step.prompt)
    // The next step literally cannot start until this one completes
```

The model executes within a single step. The execution loop controls progression.

## Quick Start

```bash
# List available recipes (discovers from all standard locations)
amplihack recipe list

# Execute a workflow recipe with context
amplihack recipe run default-workflow \
  --context task_description="Add user authentication" \
  --context repo_path="."

# Dry run -- see what would execute without running anything
amplihack recipe run verification-workflow --dry-run

# Validate a recipe file without executing it
amplihack recipe validate my-recipe.yaml

# Run with a specific SDK adapter
amplihack recipe run default-workflow \
  --adapter copilot \
  --context task_description="Fix login bug" \
  --context repo_path="."
```

**Expected output from `amplihack recipe list`**:

```
Available recipes:
  default-workflow        22-step development workflow (requirements through merge)
  verification-workflow   Post-implementation verification and testing
  investigation           Deep codebase analysis and understanding
  code-review             Multi-perspective code review
  security-audit          Security-focused analysis pipeline
  refactor                Systematic refactoring with safety checks
  bug-triage              Bug investigation and root cause analysis
  ddd-workflow            Document-driven development (6 phases)
  ci-diagnostic           CI failure diagnosis and fix loop
  quick-fix               Lightweight fix for simple issues
```

## Recipe YAML Format

A recipe is a YAML file with a flat structure: metadata at the top, then a list of steps.

### Minimal Example

```yaml
name: hello-recipe
description: Minimal recipe demonstrating the format
version: "1.0"

steps:
  - id: greet
    agent: amplihack:builder
    prompt: "Print 'Hello from Recipe Runner' to stdout"
```

### Full Schema

```yaml
name: default-workflow # Unique recipe identifier
description: "22-step development workflow" # Human-readable summary
version: "1.0" # Semver for the recipe
author: amplihack # Optional

# Context variables -- passed at runtime via --context JSON
context:
  task_description: "" # Required: what to build
  repo_path: "." # Optional: repository root
  branch_name: "" # Optional: override branch name

# Steps execute sequentially, top to bottom
steps:
  - id: clarify-requirements # Step identifier (required, unique within recipe)
    agent: amplihack:prompt-writer # Which agent handles this step (namespace:name)
    prompt: |
      Analyze and clarify the following task:
      {{task_description}}

      Rewrite as unambiguous, testable requirements.
    output: clarified_requirements # Store result in context under this key

  - id: run-tests
    type: bash # Shell command instead of agent call
    command: "cd {{repo_path}} && python -m pytest tests/ -x"
    output: test_output

  - id: design
    agent: amplihack:architect
    prompt: |
      Design a solution for:
      {{task_description}}

      Requirements:
      {{clarified_requirements}}
    condition: "clarified_requirements" # Skip if previous step output is falsy
    output: design_spec

  - id: parse-test-results
    type: bash
    command: "cd {{repo_path}} && python -m pytest --json-report tests/"
    parse_json: true # Parse stdout as JSON and store as dict in context
    output: test_results
```

### Step Fields

| Field        | Type        | Required | Description                                                                    |
| ------------ | ----------- | -------- | ------------------------------------------------------------------------------ |
| `id`         | string      | Yes      | Unique step identifier within the recipe                                       |
| `agent`      | string      | No       | Agent reference in `namespace:name` format                                     |
| `type`       | string      | No       | `agent` (default when `agent`/`prompt` present), `bash`, or `recipe`           |
| `prompt`     | string      | No       | Prompt template sent to the agent                                              |
| `command`    | string      | No       | Shell command (when `type: bash`)                                              |
| `recipe`     | string      | No       | Sub-recipe name to invoke (when `type: recipe`)                                |
| `context`    | dict        | No       | Extra context key/value pairs merged into the sub-recipe (when `type: recipe`) |
| `output`     | string      | No       | Context key to store step result under                                         |
| `condition`  | string      | No       | Python expression; step skips when false                                       |
| `parse_json` | bool        | No       | Parse stdout as JSON and store as dict in context                              |
| `mode`       | string      | No       | Agent mode hint (e.g. `ANALYZE`, `DESIGN`)                                     |
| `timeout`    | int or None | No       | Timeout in seconds for bash steps (default: None = no timeout)                 |
| `env`        | dict        | No       | Names beginning with `AMPLIHACK_` mapped to string values, added to the environment of an agent step's child exactly as written. The pinned runner (see `claude-plugin/recipe-runner.rev`) passes it on for agent steps only and checks each entry when it reads the recipe: an entry cannot set `PATH`, `HOME`, a credential or a variable the runner sets itself. The launcher acts on the two Claude step settings and the `AMPLIHACK_CLAUDE_RUN_PROMPT` mark only when `AMPLIHACK_CLAUDE_STEP_SETTINGS=1`; see [Environment Variables](../reference/environment-variables.md#amplihack_claude_step_settings) |

### Recipe Step (`type: recipe`)

A `recipe` step invokes another recipe as a sub-step, enabling composition of complex workflows from simpler building blocks.

```yaml
steps:
  - id: run-quality-audit
    type: recipe
    recipe: quality-audit-cycle
    context:
      target_path: src/amplihack
    output: quality_audit_results
```

**Recursion guard**: Sub-recipes can themselves contain `recipe` steps (up to a maximum depth of 3). Deeper nesting raises an error to prevent infinite loops.

**Context merging**: The sub-recipe starts with a copy of the current context, then the step-level `context` dict is merged on top. Mutations inside the sub-recipe do not propagate back to the parent recipe.

### Bash Step Timeouts

Bash steps have no timeout by default (timeout: None), allowing long-running operations to complete naturally. Optionally specify a timeout in seconds:

```yaml
steps:
  - id: run-tests
    type: bash
    command: "cd {{repo_path}} && python -m pytest tests/ -x"
    timeout: 300 # 5-minute timeout for long test suites
    output: test_output

  - id: git-operations
    type: bash
    command: "git fetch origin && git rebase origin/main"
    # No timeout specified = runs until completion
```

**Note**: Agent steps have never had timeouts and continue to run until the agent completes.

### Template Variables

Use `{{variable}}` to inject context values or previous step outputs into prompts and commands.

- `{{task_description}}` -- from the `context` block or `--context` CLI flag
- `{{repo_path}}` -- from context
- `{{clarified_requirements}}` -- output from a prior step stored via `output` field
- `{{nested.key}}` -- dot notation for nested dict values (from `parse_json` steps)

**Bash steps also receive context as environment variables.** Every context key
is exported (ASCII-uppercased) to bash steps and nested sub-recipes, so a `bash`
step can read `$TASK_DESCRIPTION` or `$REPO_PATH` directly — including under
`set -u`. Reserved names (`PATH`, `LD_PRELOAD`, `BASH_ENV`, `IFS`, `AMPLIHACK_*`,
…) are never exported. See
[Recipe Context Environment Export](../reference/recipe-context-environment.md).

## SDK Adapters

The Recipe Runner uses an adapter pattern to execute agent steps across different AI backends. The adapter interface has two methods: `execute_agent_step(prompt, ...)` and `execute_bash_step(command, ...)`.

### Claude Agent SDK (Default)

Used when the Claude Agent SDK is installed. Calls agents as Claude Code subprocesses with full tool access.

```bash
amplihack recipe run default-workflow --adapter claude \
  --context '{"task_description": "Add rate limiting"}'
```

### GitHub Copilot SDK

For teams using GitHub Copilot CLI as their primary coding agent.

```bash
amplihack recipe run default-workflow --adapter copilot \
  --context '{"task_description": "Add rate limiting"}'
```

### CLI Subprocess (Fallback)

Generic adapter that shells out to any CLI tool. Works with any agent runtime that accepts prompts via stdin or arguments.

```bash
amplihack recipe run default-workflow --adapter cli \
  --context '{"task_description": "Add rate limiting"}'
```

### Adapter Selection

The runner selects an adapter automatically based on what is installed:

1. Claude Agent SDK -- if `claude` CLI is available
2. GitHub Copilot SDK -- if `copilot` CLI is available
3. CLI Subprocess -- always available as fallback

Override with `--adapter <name>`.

## Available Recipes

amplihack ships with recipes covering the most common development workflows.

| Recipe                  | Steps | Description                                             |
| ----------------------- | ----- | ------------------------------------------------------- |
| `default-workflow`      | 22    | Full development lifecycle: requirements through merge  |
| `verification-workflow` | 8     | Post-implementation testing and validation              |
| `investigation`         | 6     | Deep codebase analysis using knowledge-archaeologist    |
| `code-review`           | 5     | Multi-perspective review (security, performance, style) |
| `security-audit`        | 7     | Security-focused analysis pipeline                      |
| `refactor`              | 9     | Systematic refactoring with regression safety checks    |
| `bug-triage`            | 6     | Bug investigation and root cause analysis               |
| `ddd-workflow`          | 12    | Document-driven development (all 6 DDD phases)          |
| `ci-diagnostic`         | 5     | CI failure diagnosis and iterative fix loop             |
| `quick-fix`             | 4     | Lightweight fix for simple, well-understood issues      |

Recipes live in `~/.amplihack/.claude/recipes/`. Run `amplihack recipe list` to see all available recipes including any custom ones you have added.

### Choosing between quick-change, auto-drive-light and auto-drive-to-merge

Three recipes take a task to a pull request with less supervision than `default-workflow` run by hand. They differ in how far they go and how much design work they do.

**[PLANNED - Implementation Pending]** The auto-drive columns below describe
the target authorization and finalization contracts. The current full composer
defaults `no_merge` to `true` for the build without propagating it to final
merging; passing it does not guarantee an open PR. Gate retirement is planned.
See [current behavior and authority](../reference/auto-drive-to-merge.md#current-behavior-and-authority).

| | `quick-change` | `auto-drive-light` | `auto-drive-to-merge` |
| --- | --- | --- | --- |
| Build | One agent session | One agent session | `default-workflow`, including design and architect steps |
| Ends at | An open PR | Verified open PR when merging disabled; confirmed merge when authorized | Verified open PR when merging disabled; confirmed merge when authorized |
| Size check | Diff limits (3 files, 150 lines by default), hands over to `default-workflow` | Eligibility rules (300 lines, no new modules, public API, schema or recipe contract changes by default), escalates to `auto-drive-to-merge` | None |
| Crusty review loop | No | Yes. A round whose findings are all minor ends the loop, and each finding is filed as its own follow-up issue linked to the task before merge | Yes, the same per-finding model |
| Readiness and finalization | No | Shared agent steps and accepted evidence | Agent steps; all 13 criteria, captured authorization, expected-head protection, and platform confirmation |
| Selected by smart-orchestrator | Yes, for small single-workstream tasks | No, run by name | No, run by name or skill |
| Existing PR | Not supported | `pr_number` or `existing_branch` | `pr_number` or `existing_branch` |

After implementation and validation, `no_merge=true` will keep a driven PR
open. The planned defaults are `false` for full and `true` for light, with
restrictions preserved through escalation. See the
[planned verify-only guide](../howto/verify-pr-with-auto-drive.md).

Use `quick-change` when you will review and merge the PR yourself. Use `auto-drive-light` for a small change that should be driven to merge without supervision. Use `auto-drive-to-merge` for a feature, a public interface change or anything that needs design.

```bash
# [PLANNED] Requires implemented and tested invocation-wide authorization.
amplihack recipe run auto-drive-light \
  -c task_description="Clarify auto-drive readiness and merge outcomes in docs/reference/auto-drive-to-merge.md" \
  -c repo_path=. \
  -c no_merge=true
```

See [Quick-Change Recipe](../reference/quick-change-recipe.md), [Auto-Drive-Light Recipe](../reference/auto-drive-light.md) and [Auto Drive To Merge Reference](../reference/auto-drive-to-merge.md).

### Recipe Discovery

The Recipe Runner automatically discovers recipes from these standard directories (in priority order):

1. **Installed Package Path** — `site-packages/amplihack/amplifier-bundle/recipes/` (absolute, works from any directory)
2. **Repository Root** — repo-root `amplifier-bundle/recipes/` (resolved via `Path(__file__)`, for editable installs)
3. **User-Installed** — `~/.amplihack/.claude/recipes/` (custom user recipes)
4. **CWD Bundle** — `amplifier-bundle/recipes/` (CWD-relative, legacy compatibility)
5. **CWD Source** — `amplifier-bundle/recipes/` (CWD-relative, development)
6. **Project-Specific** — `.claude/recipes/` (project-local recipes, can override)

Later directories override earlier ones when recipe names collide. All bundled recipes are automatically available after installation without additional configuration.

**Key Feature (v0.9.0)**: Recipe discovery includes the binary-relative path, ensuring all 16 bundled recipes are discoverable when you run amplihack from any working directory, not just from the amplihack repository itself.

```bash
# List all discovered recipes
amplihack recipe list

# Show details of a specific recipe
amplihack recipe show default-workflow
```

### Recipe discovery and the manifest

Recipes are discovered by **filesystem glob**: any `amplifier-bundle/recipes/*.yaml`
is reachable by its filename stem. There is no registration step — adding the file
is the registration.

`_recipe_manifest.json` reads like a registry and is not one. `validate_recipe_manifest`
(`crates/amplihack-cli/src/commands/install/bundle_compat.rs`) checks only that
`smart-orchestrator` and the required `smart-*` entries are present with non-empty
string values. Nothing compares the stored hashes against file content, and nothing
in the repository regenerates them, so most entries are decorative and several are
stale against their own files.

Earlier revisions of this document described `amplihack recipe manifest update`,
`amplihack recipe manifest check`, and `amplihack recipe sync`, along with a sync
flow against an upstream recipes repository. **None of those commands exist.** The
real subcommands are:

```bash
amplihack recipe run <name|path>    # run a recipe
amplihack recipe list              # list what is discoverable
amplihack recipe validate <path>   # validate a recipe file
amplihack recipe show <name>       # show recipe details
```

`crates/amplihack-cli/tests/issue_1348_documented_cli_commands_exist.rs` keeps this
honest: it extracts every `amplihack ...` invocation from the docs and fails when one
names a subcommand the CLI does not define. Documentation that describes a command
nobody can run is worse than no documentation — it sends a reader looking for a bug
in their environment.


## Creating Custom Recipes

1. Create a YAML file in `~/.amplihack/.claude/recipes/`:

```yaml
# ~/.amplihack/.claude/recipes/my-workflow.yaml
name: my-workflow
description: "Custom workflow for frontend components"
version: "1.0"

context:
  component_name: ""
  repo_path: "."

steps:
  - id: scaffold
    type: bash
    command: "mkdir -p {{repo_path}}/src/components/{{component_name}}"

  - id: design-api
    agent: amplihack:api-designer
    prompt: |
      Design the public API for a React component named {{component_name}}.
      Follow the project's existing component patterns.
    output: api_design

  - id: implement
    agent: amplihack:builder
    prompt: |
      Implement the {{component_name}} component based on this API design:
      {{api_design}}
    output: implementation

  - id: write-tests
    agent: amplihack:tester
    prompt: |
      Write tests for {{component_name}} covering:
      - Rendering
      - User interactions
      - Edge cases

  - id: run-tests
    type: bash
    command: "cd {{repo_path}} && npm test -- --testPathPattern={{component_name}}"
```

2. Validate the recipe:

```bash
amplihack recipe validate my-workflow.yaml
```

Expected output:

```
Validating my-workflow.yaml...
  [OK] Valid YAML syntax
  [OK] Required fields present (name, steps)
  [OK] All step names unique
  [OK] Template variables resolve against context
  [OK] Agent references valid (api-designer, builder, tester)
  [OK] No circular dependencies

Recipe "my-workflow" is valid (5 steps).
```

3. Run it:

```bash
amplihack recipe run my-workflow \
  --context component_name="UserAvatar" \
  --context repo_path="."
```

## Troubleshooting

### Recipe Discovery Issues

**Problem**: `amplihack recipe list` shows no recipes or missing expected recipes.

**Solution**: Recipe discovery automatically searches standard locations. Verify bundled recipes exist:

```bash
# Check bundled recipe locations
ls amplifier-bundle/recipes/*.yaml
ls amplifier-bundle/recipes/*.yaml

# Check user-installed recipes
ls ~/.amplihack/.claude/recipes/*.yaml

# Check project-specific recipes
ls .claude/recipes/*.yaml
```

All bundled recipes (default-workflow, investigation, etc.) are automatically discovered. No manual installation required.

### Context Validation Errors

**Problem**: Recipe fails with "Invalid context format" or "Missing required context variable".

**Solution**: Use clear `key=value` format with fail-fast validation:

```bash
# Correct format (key=value pairs)
amplihack recipe run default-workflow \
  --context task_description="Add authentication" \
  --context repo_path="."

# Wrong format (will fail with clear error)
amplihack recipe run default-workflow \
  --context '{"task_description": "Add auth"}'  # ❌ JSON format not supported
```

Context validation now provides immediate, actionable error messages indicating which variables are missing or malformed.

### Agent Reference Errors

**Problem**: Recipe validation fails with "Agent not found" for `amplihack:agent-name`.

**Solution**: All recipes use correct `amplihack:` namespace for agents:

```yaml
# Correct agent reference
steps:
  - id: design
    agent: amplihack:architect  # ✅ Includes namespace
    prompt: "Design solution..."

# Wrong agent reference
steps:
  - id: design
    agent: architect  # ❌ Missing namespace (older format)
    prompt: "Design solution..."
```

All bundled recipes have been updated to use proper `amplihack:` namespace references.

### Dry-Run JSON Issues

**Problem**: Dry-run mode with conditional steps or `parse_json=true` produces invalid output.

**Solution**: Dry-run now outputs valid mock JSON for conditional steps:

```bash
# Dry-run with JSON parsing steps
amplihack recipe run default-workflow --dry-run

# Expected output for parse_json steps
[Step 5/22] parse-test-results (type: bash, parse_json: true)
  Would execute: pytest --json-report
  Would parse as JSON: {"mock": "data", "status": "dry-run"}
  → Output: test_results

# Conditional steps show evaluation
[Step 10/22] deploy (condition: tests_pass)
  Would evaluate condition: tests_pass = {"mock": "data"}
  Condition would evaluate to: true
  Would run agent: amplihack:deployment
```

Dry-run mode now handles all step types including bash commands with JSON parsing and conditional execution.

### YAML Syntax Errors

**Problem**: Recipe validation fails with YAML parse errors.

**Solution**: All recipe YAML files have been validated and parse successfully:

```bash
# Validate before running
amplihack recipe validate my-recipe.yaml

# Expected successful validation output
Validating my-recipe.yaml...
  [OK] Valid YAML syntax
  [OK] Required fields present (name, steps)
  [OK] All step IDs unique
  [OK] Agent references valid
  [OK] Template variables resolve

Recipe "my-recipe" is valid (5 steps)
```

All bundled recipes pass YAML validation without errors.

## Integration with Amplihack

### Dev Orchestrator

When `dev-orchestrator` is invoked, it routes through the `smart-orchestrator`
recipe. Development work then executes the `default-workflow` skill/recipe with
code-enforced ordering, checkpoints, recursion guards, and quality gates.

```bash
# Normal: orchestrated execution
amplihack recipe run smart-orchestrator \
  --context task_description="Add user authentication"

# Direct compatibility: run the default workflow recipe
amplihack recipe run default-workflow \
  --context task_description="Add user authentication"
```

The recipe version is canonical because it cannot skip steps.

### Existing Agents

Recipes reference agents by their filename (without `.md`) from `~/.amplihack/.claude/agents/amplihack/`. All 37 agents work with the Recipe Runner:

- Core agents: `architect`, `builder`, `reviewer`, `tester`
- Specialized agents: `security`, `database`, `optimizer`, `cleanup`, `analyzer`
- Workflow agents: `prompt-writer`, `ambiguity`, `patterns`

### Workflow Files

Legacy markdown workflow files are deprecated compatibility references. The
`default-workflow` skill/recipe is the canonical representation for the default
development workflow. Update `amplifier-bundle/skills/default-workflow/SKILL.md`
for user-facing documentation and `amplifier-bundle/recipes/default-workflow.yaml`
for executable behavior.

### CLI Integration

Recipe Runner commands are available under the `amplihack recipe` subcommand group:

```
amplihack recipe list                    # List available recipes
amplihack recipe run <name> [options]    # Execute a recipe
amplihack recipe validate <file>         # Validate recipe YAML
amplihack recipe show <name>             # Print recipe steps and metadata
```
