# Workflow Provider Abstraction

> [Home](../index.md) > [Features](README.md) > Workflow Provider Abstraction

The `amplihack workflow` helpers expose provider capabilities and operation
results as JSON. The Rust models live in `amplihack-workflows`. The CLI
runs the provider commands.

## What this feature does

For GitHub and Azure Repos, `change-request publish` looks for an open
pull request with the requested source and base branches. It reuses a
match or creates a pull request. A missing `gh` or `az` command returns
`BlockedManualProvider`. A manual provider returns `ManualRequired` with
instructions for the operator.

The default workflow publishes separately through `workflow_publish_pr.sh`.
It also automates publication on both hosts.

## Quick start

Run the workflow normally:

```bash
export NODE_OPTIONS=--max-old-space-size=32768

amplihack recipe run default-workflow \
  -c task_description="Fix authentication timeout" \
  -c repo_path=. \
  --format json
```

Inspect provider routing directly:

```bash
amplihack workflow detect-provider --repo . --format json
```

This GitHub example omits the repository and provider context fields.

```json
{
  "schema_version": 1,
  "provider": "GitHub",
  "operation": "DetectProvider",
  "status": "Succeeded",
  "next_action": "No further provider setup is required.",
  "warnings": [],
  "data": {
    "capabilities": {
      "tracking_items": "Automated",
      "change_requests": "Automated",
      "stale_cleanup": "Automated"
    }
  }
}
```

## Helper commands

The workflow helper surface is intentionally small:

```bash
amplihack workflow detect-provider --repo . --format json
amplihack workflow change-request publish --provider github --source-branch feat/timeout --base-branch main --title "Fix timeout" --format json
amplihack workflow change-request publish --provider azure-devops --source-branch feat/timeout --base-branch main --title "Fix timeout" --format json
amplihack workflow terminal-state --terminal-state MANUAL_REQUIRED --format json
amplihack workflow cleanup-stale --provider github --dry-run --format json
amplihack workflow simulate-recipe default-workflow --scenario github-success --format json
```

## Provider behavior

| Provider | Tracking items | Automated publication |
| --- | --- | --- |
| GitHub | GitHub issues | `gh pr` |
| Azure DevOps | Azure Boards | `az repos pr` |
| Manual | Manual action | None |

`cleanup-stale` always returns a dry-run plan. With `--apply` it reports
`ManualRequired` if any requests qualify for closure. The operator must
close those requests.

## See also

- [Provider-Neutral Workflow Architecture](../concepts/multi-provider-workflow-architecture.md)
- [Provider-Neutral Workflow API](../reference/workflow-provider-contract.md)
- [Configure Provider-Neutral Workflows](../howto/configure-provider-neutral-workflows.md)
- [Recipe Simulation Reference](../reference/workflow-simulation.md)
