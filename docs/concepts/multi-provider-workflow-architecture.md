# Provider-Neutral Workflow Architecture

> [Home](../index.md) > Concepts > Provider-Neutral Workflow Architecture

The `amplihack workflow` commands share a Rust model for repository
providers, change requests and workflow outcomes. Callers can request
JSON to distinguish successful operations from actions that need a person.

## Contents

- [The model](#the-model)
- [Provider boundary](#provider-boundary)
- [Deterministic helpers](#deterministic-helpers)
- [Provider states](#provider-states)
- [Why this shape](#why-this-shape)
- [Related documentation](#related-documentation)

## The model

The pure `amplihack-workflows` domain layer owns provider-neutral concepts:

| Concept | Meaning |
| --- | --- |
| `RepositoryProvider` | The detected provider, `GitHub`, `AzureDevOps` or `Manual`. |
| `ChangeRequest` | A reviewable change such as a pull request. |
| `HelperOperation` | The action requested from a workflow helper. |
| `TerminalState` | The explicit final workflow state, including success, blocked, manual, and failure states. |

The CLI owns adapters because adapters depend on host tools and credentials:

```text
recipe YAML
  -> amplihack workflow <helper> --format json
  -> amplihack-cli provider adapter
  -> amplihack-workflows domain model
  -> structured JSON result
  -> deterministic recipe validation
```

## Provider boundary

For publication, the CLI looks for an open pull request with the given
source and base branches before creating one. It uses `gh pr` for GitHub and
`az repos pr` for Azure DevOps. A repository classified as `Manual` needs
a person to publish the change. For example, the publication helper returns

```json
{
  "schema_version": 1,
  "provider": "Manual",
  "operation": "PublishChangeRequest",
  "status": "ManualRequired",
  "next_action": "Create the provider change request manually, then rerun status detection.",
  "warnings": [],
  "data": {
    "change_request": null,
    "manual_action": {
      "action": "CreateProviderChangeRequest",
      "instructions": "Create a provider change request from feat/auth-timeout to main titled 'Handle timeouts'.",
      "required_inputs": ["source_branch", "base_branch", "title"]
    }
  }
}
```

## Deterministic helpers

The CLI exposes five workflow helpers. Each accepts `--format json`.

| Helper | Deterministic responsibility |
| --- | --- |
| `amplihack workflow detect-provider` | Normalize the Git remote and classify the provider. |
| `amplihack workflow change-request publish` | Publish or describe the required manual publication action. |
| `amplihack workflow terminal-state` | Validate final workflow evidence and emit one terminal state. |
| `amplihack workflow cleanup-stale` | Evaluate supplied candidates without closing them. Even with `--apply`, eligible closures require manual action. |
| `amplihack workflow simulate-recipe` | Run a local recipe simulation from a scenario. |

## Provider states

Provider helpers use these stable state values:

| State | Meaning |
| --- | --- |
| `Succeeded` | The provider operation completed and returned durable evidence. |
| `ManualRequired` | The operator needs to perform the action in `next_action`. |
| `BlockedManualProvider` | The provider path is blocked by missing credentials, permissions, tooling, or unsupported API behavior. |
| `Failed` | The operation failed and cannot be treated as terminal success. |

`ManualRequired` and `BlockedManualProvider` are not success-shaped fallbacks.
They are auditable terminal or intermediate states that downstream recipes must
surface in final output.

## Why this shape

The architecture keeps the simple parts simple and the judgment-heavy parts
adaptable:

| Decision | Benefit |
| --- | --- |
| Pure domain layer | Provider concepts are tested without live GitHub or Azure DevOps calls. |
| CLI-owned adapters | Host tools, auth, and filesystem access stay at the edge. |
| Typed JSON helpers | Recipes consume stable contracts instead of parsing fragile command text. |
| Simulation tests | Success, failure, manual, and blocked paths are reproducible without external services. |

## Related documentation

- [Provider-Neutral Workflow Reference](../reference/workflow-provider-contract.md)
- [Multi-Provider Workflow Reference](../reference/multi-provider-workflow.md)
- [Configure Provider-Neutral Workflows](../howto/configure-provider-neutral-workflows.md)
- [Recipe Simulation Reference](../reference/workflow-simulation.md)
- [Workflow Terminal-State Reference](../reference/workflow-terminal-state.md)
