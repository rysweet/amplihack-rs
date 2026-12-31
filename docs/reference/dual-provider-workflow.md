# Provider-Aware Workflow Prep Reference

> [Home](../index.md) > Reference > Provider-Aware Workflow Prep

This compatibility reference points the old dual-provider workflow prep contract
at the current provider-neutral workflow API.

## Contract

The `amplihack workflow` command line has two helpers of this contract:

```bash
amplihack workflow detect-provider --repo . --format json
```

It reports the operation `DetectProvider`, with `repository`, `capabilities`
and `provider_context` in `data`. The `workflow-prep` recipe does not call it:
the recipe detects the host and handles work items in its own shell step.

`change-request publish` publishes a change request where that is supported and
otherwise returns a manual action.

## Provider isolation

The command line runs provider commands only inside provider adapters:

| Provider | Allowed adapter commands |
| --- | --- |
| GitHub | GitHub issue and pull-request operations through `gh`. |
| Azure DevOps | Azure Boards operations through `az` when configured. |
| Local | No remote provider commands. |
| Unsupported | No remote provider commands. |

Azure DevOps, local, and unsupported repositories do not fall back to GitHub
commands. Missing automation returns `ManualRequired` or
`BlockedManualProvider` with `next_action`.

## Related documentation

- [Provider-Neutral Workflow API](workflow-provider-contract.md)
- [Multi-Provider Workflow Reference](multi-provider-workflow.md)
- [Configure Provider-Neutral Workflows](../howto/configure-provider-neutral-workflows.md)
