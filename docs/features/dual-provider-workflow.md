# Provider-Aware Workflow Tracking

> [Home](../index.md) > [Features](README.md) > Provider-Aware Workflow Tracking

This page is the compatibility entry point for provider-aware workflow tracking.
The current implementation is the provider-neutral workflow abstraction:

- [Workflow Provider Abstraction](workflow-provider-abstraction.md)
- [Provider-Neutral Workflow Architecture](../concepts/multi-provider-workflow-architecture.md)
- [Provider-Neutral Workflow API](../reference/workflow-provider-contract.md)
- [Configure Provider-Neutral Workflows](../howto/configure-provider-neutral-workflows.md)

## Workflow commands

| Concern | Current contract |
| --- | --- |
| Host detection | `amplihack workflow detect-provider` returns `GitHub`, `AzureDevOps`, or `Manual`. |
| Tracking items | Provider context exposes provider-neutral tracking capability state. |
| Change requests | On GitHub and Azure Repos, `amplihack workflow change-request publish` reuses an open pull request for the branches or creates one. |
| Terminal state | `amplihack workflow terminal-state` emits explicit final states and next actions. |
| Stale cleanup | `amplihack workflow cleanup-stale` only produces a dry-run plan. Even with `--apply` it closes nothing. |

## Provider behavior

| Provider | Tracking behavior | Publication behavior |
| --- | --- | --- |
| GitHub | GitHub issues | Automated with `gh pr`. |
| Azure DevOps | Azure Boards | Automated with `az repos pr`. |
| Manual | Manual or local workflow reference | `ManualRequired` with a next action. |

If `gh` or `az` is missing, publication for the corresponding provider
returns `BlockedManualProvider`. A manual provider runs neither command.
