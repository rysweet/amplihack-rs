# Tutorial: Simulate Provider-Neutral Workflows

> [Home](../index.md) > Tutorials > Simulate Provider-Neutral Workflows

This tutorial shows how to validate a workflow path without live provider calls.

## 1. Define an Azure DevOps scenario

Pass a readable YAML file to `--scenario`. An unreadable path or a bare
scenario name with no matching file selects a built-in GitHub example.

```bash
cat > azure.yaml <<'EOF'
name: azure-publication
recipe: default-workflow
provider:
  kind: AzureDevOps
  capabilities:
    tracking_items: Automated
    change_requests: Automated
    stale_cleanup: ManualRequired
expect:
  terminal_state: FOLLOWUP_CREATED
  terminal_success: true
  forbidden_calls: [gh.issue.create, gh.pr.create]
EOF
```

## 2. Run the simulation

```bash
amplihack workflow simulate-recipe default-workflow \
  --scenario azure.yaml --format json > simulation.json
jq '.provider, .data.terminal_state, .data.terminal_success, .data.provider_calls' simulation.json
```

Expected output

```text
"AzureDevOps"
"FOLLOWUP_CREATED"
true
[
  "az.boards.work-item.create",
  "az.repos.pr.create"
]
```

## 3. Interpret the result

The simulator derives calls from the provider capabilities and rejects
forbidden calls. Here it models Azure Boards and Azure Repos creation.
Without a finalizer, the terminal values come from `expect`. They do not
confirm that a live workflow ran or a pull request exists.

For reference details, see [Recipe Simulation Reference](../reference/workflow-simulation.md).
