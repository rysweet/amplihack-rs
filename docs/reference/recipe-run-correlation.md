# Recipe Run Correlation Reference

Reference for the stable run identity and log pointer contract used by
`amplihack recipe run`.

## Contents

- [Run identity](#run-identity)
- [stderr log pointer lines](#stderr-log-pointer-lines)
- [Pointer event schema](#pointer-event-schema)
- [Final result fields](#final-result-fields)
- [Configuration](#configuration)
- [Security and privacy](#security-and-privacy)
- [Examples](#examples)

## Run identity

Every `amplihack recipe run` invocation gets one UUID run identity. The value is
stable for the whole invocation and is exposed to the `recipe-runner-rs` child as
`AMPLIHACK_RECIPE_RUN_ID`.

```text
5b60657b-76ef-4f49-8a22-8b89ed75f43e
```

The run identity is a correlation handle only. It is not an authentication token,
authorization token, lock name, or persistence key.

The CLI generates the value before launching `recipe-runner-rs`. The wrapper
passes it to the runner as `AMPLIHACK_RECIPE_RUN_ID`; the runner side of this
contract copies that environment value into JSONL events when structured logging
is enabled. The wrapper does not rewrite JSONL files after the child exits.
Nested recipe steps, shell steps, agents, structured logs, terminal logs, and
final JSON output can all use the same value to correlate output from one recipe
run.

The printed `Run ID:` and the result's `run_folder_id` are another value: the
run folder id (`AMPLIHACK_RUN_ID`). It stays the same across retries and
resumes, and `recipe resume`, `recipe waiting` and `recipe guide` take it.
`recipe stop` takes the correlation id. A run without a folder has no
`run_folder_id`, and its table prints the correlation id.

## stderr log pointer lines

`amplihack recipe run` emits exactly two wrapper-owned pointer lines to
`stderr` per attempt:

1. An `early` pointer as the attempt starts. On the ordinary path
   `recipe-runner-rs` has been probed and spawned by then; the line is
   written once `spawn()` has returned a child, so nothing the runner prints
   can precede it (its `stderr` is piped and relayed afterwards). On the
   paths where the runner is not spawned at all the pointer is still
   emitted for a failed capability check, a failed spawn, and an orphan
   stop -- a parent that exited, which leaves `orphaned.json` beside the
   final record.
2. A `final` pointer when the wrapper reaches a terminal status.

One case writes a second `final` pointer with the same `run_id`: a drive that
failed with its pull request open, and that `recipe run` then paused. The first
says `failure`, as the attempt ended, and the second says `paused`, as the run
ended. The last `final` pointer is the one that counts.

An attempt abandoned on `SIGINT`, `SIGTERM` or `SIGHUP` before the runner is
spawned is the one case that emits no pointer pair at all: the wrapper
returns the stop signal without building a correlation. A reader must
therefore treat a missing pair as possible, not as evidence that no attempt
was started.

A run that retries after a transient failure starts a new correlation ID for
each attempt, so it emits one such pair per attempt. The `run_dir` is the
same in all of them: the folder is what the attempts share, and its
`run.json` lists every attempt's correlation ID under `attempts[]`.

Each line starts with the stable prefix `amplihack.recipe.log_pointer ` followed
by one JSON object:

```text
amplihack.recipe.log_pointer {"schema_version":1,"event":"early","run_id":"5b60657b-76ef-4f49-8a22-8b89ed75f43e","recipe_name":"default-workflow","cwd":"/home/user/src/myapp","worktree":"/home/user/src/myapp","run_dir":"/home/user/.amplihack/work/runs/5b60657b-76ef-4f49-8a22-8b89ed75f43e","branch":"main","task_description":"Fix flaky retry tests","issue_number":"753","runner_path":"/home/user/.local/bin/recipe-runner-rs","timestamp":"2026-06-12T03:55:11Z"}
```

The final pointer uses the same `run_id`:

```text
amplihack.recipe.log_pointer {"schema_version":1,"event":"final","run_id":"5b60657b-76ef-4f49-8a22-8b89ed75f43e","recipe_name":"default-workflow","status":"success","cwd":"/home/user/src/myapp","worktree":"/home/user/src/myapp","branch":"main","task_description":"Fix flaky retry tests","issue_number":"753","child_pid":41822,"exit_code":0,"runner_path":"/home/user/.local/bin/recipe-runner-rs","log_paths":{"jsonl":"/tmp/default-workflow.jsonl"},"timestamp":"2026-06-12T04:21:39Z"}
```

Use the prefix for fast log filtering and the JSON payload for structured
correlation.

## Pointer event schema

Pointer events are JSON objects serialized by the CLI wrapper. Unknown fields are
additive; consumers must ignore fields they do not understand.

| Field | Type | Allowed on | Required | Description |
| --- | --- | --- | --- | --- |
| `schema_version` | integer | early, final | yes | Pointer schema version. Current value is `1`. |
| `event` | string | early, final | yes | `early` or `final`. |
| `run_id` | string | early, final | yes | UUID for the recipe invocation. Matches `AMPLIHACK_RECIPE_RUN_ID`. |
| `recipe_name` | string | early, final | yes | Resolved recipe identity used to launch the runner: the YAML `name` when available, otherwise the CLI recipe argument. |
| `cwd` | string | early, final | yes | Effective execution directory after resolving `--working-dir`; this is not necessarily the parent process directory. |
| `worktree` | string | early, final | no | Git worktree root discovered from `cwd`; outside Git, this equals `cwd`. |
| `run_dir` | string | early, final | no | Absolute path of the run's folder (`<work root>/runs/<id>`). Written where the run has a workspace; omitted for capability probes and dry runs, and omitted rather than truncated if it exceeds 4096 bytes. `recipe guide` reads it to find the run. Additive: `schema_version` stays `1`. |
| `branch` | string | early, final | no | Current Git branch when available. Omitted outside Git or detached HEAD. |
| `task_description` | string | early, final | no | Explicit `task_description` context value, capped for log safety. |
| `issue_number` | string | early, final | no | Explicit issue number context value when supplied. |
| `issue_url` | string | early, final | no | Explicit issue URL context value when supplied. |
| `pr_number` | string | early, final | no | Explicit pull request number context value when supplied. |
| `pr_url` | string | early, final | no | Explicit pull request URL context value when supplied. |
| `work_item_id` | string | early, final | no | Explicit Azure Boards or external work item ID when supplied. |
| `work_item_url` | string | early, final | no | Explicit external work item URL when supplied. |
| `runner_path` | string | early, final | yes | `recipe-runner-rs` executable path selected by the wrapper. |
| `agent_binary` | string | early, final | no | Agent CLI the steps run under (`claude`, `copilot`, `codex` or `amplifier`), resolved once at entry. |
| `agent_binary_source` | string | early, final | no | Resolver layer that chose `agent_binary`: `env`, `user_config`, `session_marker`, `launcher_context` or `default`. See [Active Agent Binary](./active-agent-binary.md#resolution-precedence). |
| `amplihack_home` | string | early, final | no | `AMPLIHACK_HOME` handed to the runner. Omitted when no home resolved. |
| `child_pid` | integer | final | no | Child `recipe-runner-rs` process ID when the child spawned. |
| `exit_code` | integer | final | no | The runner child's own exit code when available, not the exit code of `amplihack recipe run`, except that it is `86` when `status` is `paused`. A build that delivered nothing has `exit_code` `0` beside `status` `failure`: the runner exited cleanly and the wrapper then ended the run as failed, so `amplihack recipe run` itself exits non-zero. |
| `status` | string | final | yes | Lowercase terminal wrapper status. See [Final statuses](#final-statuses). |
| `parent_pid` | integer | final | no | PID of the parent `amplihack recipe run` that exited. Present only when `status` is `orphaned`. |
| `tree_id` | string | final | no | Value of `AMPLIHACK_TREE_ID` when set. Present only when `status` is `orphaned`. |
| `reason` | string | final | no | Why the run ended as it did. Fixed text `parent recipe run exited` when `status` is `orphaned`. When `status` is `failure` because the build delivered nothing, one line built from the build report. When the build report could not tell whether the build delivered (`delivered` `null`), a line built the same way, whatever the `status`. Its wording is for people and is not a contract; read `status` and `delivery`. See [A build that delivered nothing](./build-goal-loop.md#a-build-that-delivered-nothing). Absent otherwise. |
| `delivery` | string | final | no | `undelivered` when the build report said `delivered` `false` (then `status` is `failure`); `unconfirmed` when it said `null`, that is, a pull request was found by branch or context but its state could not be read (`status` unchanged). See [A build that delivered nothing](./build-goal-loop.md#a-build-that-delivered-nothing). Absent otherwise. |
| `log_paths` | object | final | no | Known child log locations, such as `jsonl`. Omitted when no path is known. |
| `timestamp` | string | early, final | yes | RFC 3339 timestamp for the pointer event. |

### Final statuses

| Status | Meaning |
| --- | --- |
| `success` | The child exited successfully and the final result was formatted. |
| `failure` | The child spawned and exited nonzero, or exited zero with a build report that says the build delivered nothing (`reason` says why). |
| `paused` | A step paused the run, or a failed drive was paused. `amplihack recipe run` exits 86, and `recipe resume` starts the run again. See [Await-Answer](./await-answer.md#exit-86). |
| `spawn_failure` | The wrapper could not spawn `recipe-runner-rs`. |
| `parse_failure` | The child exited but stdout could not be parsed as the expected recipe result. |
| `orphaned` | A nested run stopped because its parent `amplihack recipe run` exited. The runner's process group was torn down and the wrapper exited `75`. See [Nested runs and orphan stops](./recipe-cli-reference.md#nested-runs-and-orphan-stops). |

A stop by signal is recorded as `failure`. The status is `orphaned` only when
the orphan stop was the first stop reason; a signal received before it keeps
`failure` and exit `128+n`.

The one-line form of the final pointer printed after a run (`status=... branch=...`)
writes `reason` last, as a JSON string (`reason="..."`), because it holds
spaces and semicolons. The JSON pointer holds it as an ordinary string field.

An orphaned final pointer has no `exit_code` field. That field holds the
runner child's own exit code, and the child was torn down, so it has none. The
`75` is the exit code of the `amplihack recipe run` wrapper process, not a
pointer field.

An orphaned final pointer looks like this:

```text
amplihack.recipe.log_pointer {"schema_version":1,"event":"final","run_id":"0c1f8e2a-6b7d-4a52-9e0f-3d4c5b6a7e81","recipe_name":"autodrive-crusty-round","status":"orphaned","cwd":"/home/user/src/myapp/worktrees/feat/retry-tests","child_pid":41907,"parent_pid":41822,"tree_id":"t-41790","reason":"parent recipe run exited","runner_path":"/home/user/.local/bin/recipe-runner-rs","timestamp":"2026-06-12T04:25:02Z"}
```

Pointer statuses are lowercase wrapper statuses. Top-level result statuses keep
the existing result-schema casing, commonly uppercase values such as `SUCCESS`,
`FAILURE`, or `PARTIAL`, or the boolean `success` field in older results.

### Metadata rules

The wrapper only logs explicit, known context:

- It copies supported issue, PR, work item, and task fields from context values.
- It does not infer issue or PR numbers from `task_description`.
- It omits unavailable fields instead of emitting empty strings.
- It caps display values at 1024 UTF-8 bytes; truncated values end with `...`
  within that byte limit.
- It never includes environment dumps, token values, stdout bodies, stderr bodies,
  or log file contents.

Supported context keys and aliases:

| Pointer field | Canonical key | Accepted aliases |
| --- | --- | --- |
| `task_description` | `task_description` | none |
| `issue_number` | `issue_number` | `issue`, `issue_id`, `github_issue_number` |
| `issue_url` | `issue_url` | `github_issue_url` |
| `pr_number` | `pr_number` | `pull_request_number`, `github_pr_number` |
| `pr_url` | `pr_url` | `pull_request_url`, `github_pr_url` |
| `work_item_id` | `work_item_id` | `work_item`, `ado_work_item_id` |
| `work_item_url` | `work_item_url` | `ado_work_item_url` |

## Final result fields

The final JSON/YAML result includes additive correlation fields when a result is
available:

```json
{
  "recipe_name": "default-workflow",
  "status": "SUCCESS",
  "run_id": "5b60657b-76ef-4f49-8a22-8b89ed75f43e",
  "run_folder_id": "3f0c9a52-6d1e-4b8a-9f57-2c41d0e7a6b3",
  "log_pointer": {
    "run_id": "5b60657b-76ef-4f49-8a22-8b89ed75f43e",
    "recipe_name": "default-workflow",
    "status": "success",
    "worktree": "/home/user/src/myapp",
    "branch": "main",
    "child_pid": 41822,
    "exit_code": 0,
    "runner_path": "/home/user/.local/bin/recipe-runner-rs",
    "log_paths": {
      "jsonl": "/tmp/default-workflow.jsonl"
    }
  },
  "step_results": []
}
```

`run_id` is the easiest field for scripts to consume. `run_folder_id` is the run
folder id. `log_pointer` is a concise
summary of the final pointer event. It intentionally omits large or sensitive
fields from the full stderr event.

The default human output shows the run folder id and a concise final pointer summary:

```text
Recipe: default-workflow
Run ID: 3f0c9a52-6d1e-4b8a-9f57-2c41d0e7a6b3
Status: ✓ Success
Log pointer: status=success branch=main worktree=/home/user/src/myapp child_pid=41822
```

## Configuration

No configuration is required to enable run correlation.

| Variable | Set by | Description |
| --- | --- | --- |
| `AMPLIHACK_RECIPE_RUN_ID` | `amplihack recipe run` | Stable UUID injected into the `recipe-runner-rs` child environment. Treat as read-only. |
| `AMPLIHACK_RECIPE_LOG_JSONL` | user or config | Optional path for structured runner events. The runner reads `AMPLIHACK_RECIPE_RUN_ID` and writes it to event `run_id` fields. Included in `log_paths.jsonl` when known. |
| `RECIPE_RUNNER_RS_PATH` | user or config | Optional path to the runner executable. Reflected as `runner_path`. |

Do not set `AMPLIHACK_RECIPE_RUN_ID` manually for normal use. The wrapper creates
a fresh value for each recipe invocation so concurrent runs never share an
identity by accident.

## Security and privacy

Pointer events are designed for correlation, not secrecy.

They may reveal local paths, branch names, task metadata, issue or PR IDs, the
runner executable path, child PID, and log file paths. They do not include child
output bodies, environment dumps, tokens, or log file contents.

Treat pointer logs like normal CI or terminal logs: safe for operational
debugging, but not a place for secrets.

## Examples

Extract both pointer events from a captured progress log:

```bash
grep '^amplihack\.recipe\.log_pointer ' recipe-progress.log \
  | sed 's/^amplihack\.recipe\.log_pointer //' \
  | jq '{event, run_id, recipe_name, status, child_pid, exit_code, log_paths}'
```

Compare the early and final run IDs:

```bash
jq -r '.run_id' result.json

grep '^amplihack\.recipe\.log_pointer ' recipe-progress.log \
  | sed 's/^amplihack\.recipe\.log_pointer //' \
  | jq -r '.run_id' \
  | sort -u
```

Find all CI log lines for a run:

```bash
run_id=$(jq -r '.run_id' result.json)
grep "$run_id" recipe-progress.log
```

## Related

- [Correlate Recipe Runs with Logs](../howto/correlate-recipe-runs.md)
- [Trace a Recipe Run Across Terminal and JSON Logs](../tutorials/recipe-run-correlation.md)
- [Recipe Runner Logging Reference](./recipe-runner-logging.md)
- [Recipe CLI Reference](./recipe-cli-reference.md)
- [RecipeResult Reference](./recipe-result.md)
