# Rust Runner Execution Architecture

How `amplihack recipe run` and `recipe-runner-rs` divide responsibility for
observable recipe execution.

## Contents

- [Overview](#overview)
- [Stream ownership](#stream-ownership)
- [Progress event model](#progress-event-model)
- [Bounded output capture](#bounded-output-capture)
- [Wrapper preservation](#wrapper-preservation)
- [Related](#related)

## Overview

Recipe execution has two layers:

| Layer | Responsibility |
| --- | --- |
| `amplihack` CLI | Resolve the recipe and runner binary, pass context, forward stderr, format the final result and set the exit status. |
| `recipe-runner-rs` | Execute steps, know active child state, emit lifecycle progress and heartbeats, retain bounded recent output, and produce the structured result. |

The runner knows which step and child are active. The CLI forwards live
diagnostics and reads the structured result to report step outcomes.

## Stream ownership

```mermaid
flowchart LR
    CLI[amplihack recipe run] --> RUNNER[recipe-runner-rs]
    RUNNER -- "stderr: progress, heartbeats, diagnostics" --> STDERR[terminal / CI log]
    RUNNER -- "stdout: final JSON result" --> CLI
    CLI -- "stdout: requested format" --> STDOUT[pipeline / user]
```

`stderr` is for live human-visible progress. `stdout` is reserved for the final
result so commands such as this remain parseable:

```bash
amplihack recipe run default-workflow \
  -c task_description="Add input validation" \
  --format json > result.json
```

## Progress event model

The runner reports recipe and step progress, including skipped steps,
and emits heartbeats during long steps. The CLI forwards stderr as it
arrives and keeps a tail for diagnostics. The wrapper also writes log pointers to stderr so a reader
can correlate the run ID with its logs. When `AMPLIHACK_RECIPE_LOG_JSONL`
is set, the JSONL path appears in the log pointer.

Progress is on stderr by default. The CLI rejects `--progress` and explains
where to find progress output.

## Bounded output capture

The runner retains recent output separately for stdout and stderr.
See the [runner settings](../reference/rust-runner-execution.md#environment-variables)
for snippet limits and the heartbeat interval.

For each step, the table shows up to the last five entries from each of
`recent_stdout` and `recent_stderr`. It truncates entries longer than 300
characters and marks the truncation. The separate `Output:` line shows
up to 200 characters. These display limits do not redact secrets.

## Wrapper preservation

The CLI parses the runner's JSON into a run result and a list of step
results. Optional run fields include `phase`, `elapsed_ms`, `heartbeat_at`
and `progress_summary`. Steps can include `step_name`, `child` and recent
output from each stream.

Both result types retain additional fields when the CLI formats them as
JSON or YAML. The `recipe run` command omits the run's `context` from both formats.

## Related

- [Rust Runner Execution Reference](../reference/rust-runner-execution.md)
- [Recipe Runner Logging Reference](../reference/recipe-runner-logging.md)
- [Recipe Runner Architecture](./recipe-runner-architecture.md)
