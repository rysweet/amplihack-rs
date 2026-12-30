# Use Default Workflow with Azure DevOps

> [Home](../index.md) > How-To > Use Default Workflow with Azure DevOps

Detect the repository provider and inspect the actions available for an
Azure DevOps remote.

## Prerequisites

Set the project heap preference for nested workflow runs:

```bash
export NODE_OPTIONS=--max-old-space-size=32768
```

Use an Azure DevOps remote:

```bash
git remote set-url origin https://dev.azure.com/acme/platform/_git/service
```

Configure Azure Boards only when you want automated work item reuse or creation:

```bash
az extension add --name azure-devops
az login
az devops configure --defaults \
  organization=https://dev.azure.com/acme \
  project=platform
```

## Run with an existing work item

```bash
amplihack recipe run default-workflow \
  -c task_description="Fix authentication timeout in AB#12345" \
  -c repo_path=. \
  --format json
```

Expected provider result:

```text
provider=AzureDevOps
tracking_item.display_ref=AB#12345
change_request.status=ManualRequired
```

## Run with a new work item

Create the item in Azure Boards and use its `AB#` reference in the task
description as above.

## Publish the change request

The default Azure DevOps configuration uses Azure Repos PR automation when the
`az` CLI and provider context are available:

```json
{
  "schema_version": 1,
  "provider": "AzureDevOps",
  "operation": "PublishChangeRequest",
  "status": "Succeeded",
  "next_action": "Monitor Azure Repos PR validation.",
  "warnings": [],
  "data": {
    "change_request": {
      "kind": "PullRequest",
      "id": "789",
      "url": "https://dev.azure.com/acme/project/_git/service/pullrequest/789",
      "state": "Open",
      "source_branch": "feat/auth-timeout",
      "base_branch": "main"
    },
    "manual_action": null
  }
}
```

If Azure Repos automation is unavailable, the helper returns a blocked provider
state with an explicit `next_action`; it must not report manual success.
To report a manual step for terminal-state validation, supply its state:

```bash
amplihack workflow terminal-state --provider azure-devops \
  --terminal-state MANUAL_REQUIRED --format json
```

## Troubleshooting

### Provider is not Azure DevOps

Run:

```bash
amplihack workflow detect-provider --repo . --format json
```

Supported Azure DevOps hosts are `dev.azure.com`, `visualstudio.com`, and
`ssh.dev.azure.com`.

### The workflow reports `BlockedManualProvider`

Read `next_action`. Common causes are missing Azure CLI auth, missing Azure
DevOps extension, missing project defaults, or insufficient permissions. Fix the
provider setup and rerun the helper.

### The workflow reports `ManualRequired`

This is expected when the current provider path is intentionally manual. Perform
the action in `next_action`, then rerun status or terminal-state validation.

## See also

- [Configure Provider-Neutral Workflows](configure-provider-neutral-workflows.md)
- [Provider-Neutral Workflow API](../reference/workflow-provider-contract.md)
- [Multi-Provider Workflow Reference](../reference/multi-provider-workflow.md)
