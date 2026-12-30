# Multitask Reference

## Architecture

Run `amplihack multitask run workstreams.json` from the repository.
`amplihack orch run workstreams.json` uses the same runner with default options.
The runner prepares a separate directory per issue, launches the children,
monitors them and writes a report.

## JSON Config Format

```json
[
  {
    "issue": 123,
    "branch": "feat/my-feature",
    "description": "Brief description shown in reports",
    "task": "Add a search box to the project list",
    "recipe": "default-workflow",
    "timeout_policy": "continue-preserve",
    "max_runtime": 10800
  }
]
```

Use one entry per issue. Each entry requires three fields.

| Field | Value |
| --- | --- |
| `issue` | Positive issue number, as an integer or decimal string |
| `branch` | Branch name for the workstream and pull request lookup |
| `task` | Instructions for the agent |

You can also set these fields.

- `description` appears in reports and defaults to `Issue #N` for issue N.
- `recipe` overrides `--recipe`, which defaults to `default-workflow`.
- `max_runtime` and `timeout_policy` set the [time budget and policy](TIMEOUT_LIFECYCLE.md#set-a-time-budget).

## Preparing workstreams

The runner looks up the URL of `origin`, falling back to `AMPLIHACK_REPO_PATH`
or the current directory. For a fresh workstream it makes a shallow clone
of the remote's default branch. If branch detection fails it tries `main`.
The clone has a 300-second timeout. A failed clone stops setup before launch.

Use `--dry-run` to see what would launch. Setup still prepares directories,
clones or reuses repositories, writes launchers and saves state.

## Recipe Runner Integration

### How Steps Execute

In recipe mode (the default), `run.sh` sets the session environment and
runs `launcher.sh`. The launcher passes the task and other context as JSON
so the shell never splits a task into arguments.

```bash
exec amplihack recipe run "$RECIPE" --context-file "$CONTEXT_JSON" --verbose
```

Recipe names and paths must be nonempty, cannot start with a hyphen and
may contain only ASCII letters, digits and `_.-/+@:`.

### Context Flow Between Steps

Recipe steps pass outputs via template variables:

```yaml
# Step 1 output stored in "clarified_requirements"
- id: "clarify-requirements"
  agent: "amplihack:prompt-writer"
  prompt: "Analyze: {{task_description}}"
  output: "clarified_requirements"

# Step 2 uses that output
- id: "design"
  agent: "amplihack:architect"
  prompt: "Design based on: {{clarified_requirements}}"
```

### Classic mode and delegates

If the recipe launcher cannot find `amplihack`, it exits with a nonzero
status. Other running workstreams continue independently. Use
`--mode classic` for a single agent session that reads `TASK.md`.

Set `AMPLIHACK_DELEGATE` to `amplihack agy`, `amplihack amplifier`,
`amplihack claude`, `amplihack codex`, `amplihack copilot` or
`amplihack gemini`. An absent or invalid override selects the active
agent binary. The launcher passes on `AMPLIHACK_MAX_DEPTH` (default 3)
and `AMPLIHACK_MAX_SESSIONS` (default 10).

## File layout per workstream

Within the [workstream directory tree](TIMEOUT_LIFECYCLE.md#state-and-resumption),
a run for issue 123 has the following layout.

```
ws-123/
  run.sh          # Session environment and launch command
  launcher.sh     # Recipe mode
  context.json    # Recipe mode
  TASK.md         # Classic mode
REPORT.md         # Final report for the run
```

See [timeout policies](TIMEOUT_LIFECYCLE.md#timeout-policies) for how the
monitor handles live children, [lifecycle states](TIMEOUT_LIFECYCLE.md#lifecycle-states)
for exit and interruption handling, and [cleanup](TIMEOUT_LIFECYCLE.md#cleanup)
for removing merged workstreams.
