# Tutorial: Provider-Aware Workflow Tracking

> [Home](../index.md) > Tutorials > Provider-Aware Workflow Tracking

This compatibility tutorial uses the provider-neutral workflow helpers. For the
simulation tutorial, see
[Tutorial: Simulate Provider-Neutral Workflows](provider-neutral-workflow-simulation.md).

## 1. Detect the provider

```bash
export NODE_OPTIONS=--max-old-space-size=32768

amplihack workflow detect-provider --repo . --format json
```

Expected output includes:

```json
{
  "schema_version": 1,
  "provider": "GitHub",
  "operation": "DetectProvider",
  "status": "Succeeded",
  "next_action": "No further provider setup is required.",
  "warnings": [],
  "data": { "capabilities": {}, "provider_context": {} }
}
```

## 2. Ensure a tracking item

Use your provider to create or select a GitHub issue or Azure Boards work
item. Include its reference in the task description. For a local repository,
follow the reported `next_action`.

## 3. Run the workflow

```bash
amplihack recipe run default-workflow \
  -c task_description="Fix authentication timeout" \
  -c repo_path=. \
  --format json
```

The final result includes provider, tracking item, change-request state, terminal
state, and required next action.

## 4. Validate manual Azure DevOps publication

If publication returns `ManualRequired`, follow `next_action` to create the
Azure Repos pull request. Report the manual step to the terminal-state helper:

```bash
amplihack workflow terminal-state \
  --provider azure-devops --terminal-state MANUAL_REQUIRED --format json
```

## See also

- [Configure Provider-Neutral Workflows](../howto/configure-provider-neutral-workflows.md)
- [Provider-Neutral Workflow API](../reference/workflow-provider-contract.md)
- [Recipe Simulation Reference](../reference/workflow-simulation.md)
