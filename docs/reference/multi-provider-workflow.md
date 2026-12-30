# Multi-Provider Workflow Reference

> [Home](../index.md) > Reference > Multi-Provider Workflow

The `amplihack workflow` commands detect the repository provider, publish
change requests and validate terminal states. GitHub and Azure DevOps have
automated adapters. Other repositories require manual action.

## Contents

- [Overview](#overview)
- [Provider detection](#provider-detection)
- [Tracking items](#tracking-items)
- [Change requests](#change-requests)
- [Terminal state](#terminal-state)
- [Recipe contract](#recipe-contract)
- [Examples](#examples)
- [Related documentation](#related-documentation)

## Overview

Use the detected provider and its capabilities to choose how to publish:

```text
amplihack workflow detect-provider
        |
        v
ProviderContext { provider, repository, capabilities }
        |
        +-- change-request publish
        +-- cleanup-stale
        +-- terminal-state
```

Pass `--format json` for machine-readable output.

## Provider detection

```bash
amplihack workflow detect-provider \
  --repo . \
  --format json
```

Selected output fields for GitHub:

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

Supported provider classifications:

| Provider | Remote examples |
| --- | --- |
| `GitHub` | `https://github.com/OWNER/REPO.git`, `git@github.com:OWNER/REPO.git`, `ssh://git@github.com/OWNER/REPO.git` |
| `AzureDevOps` | `https://dev.azure.com/ORG/PROJECT/_git/REPO`, `https://ORG.visualstudio.com/PROJECT/_git/REPO`, `git@ssh.dev.azure.com:v3/ORG/PROJECT/REPO` |
| `Manual` | Missing `origin`, local repository or unrecognized provider |

Classification matches host components, not arbitrary substrings. A remote such
as `https://github.com.evil.example/acme/service.git` is `Manual`, not
`GitHub`.

## Tracking items

The preparation recipe handles [issue extraction](workflow-issue-extraction.md).
A local tracking reference can identify the task without a remote issue.

## Change requests

```bash
amplihack workflow change-request publish \
  --provider github \
  --source-branch feat/auth-timeout \
  --base-branch main \
  --title "Fix authentication timeout" \
  --format json
```

Use `--provider github` for GitHub or `--provider azure-devops` for Azure
Repos. Each adapter checks for an existing pull request before creating one.
With `--provider manual` the result has status `ManualRequired`, a null
`data.change_request` and instructions in `data.manual_action`.

Manual states are explicit workflow output. They are never converted into
successful publication evidence unless a later provider status query proves a
matching change request exists.

## Terminal state

Provider-aware finalization uses the shared terminal-state contract:

```bash
amplihack workflow terminal-state \
  --provider manual \
  --terminal-state MANUAL_REQUIRED \
  --required-next-action "Create the change request manually." \
  --evidence provider=Manual \
  --format json
```

The command validates the supplied state, evidence and next action.
Pass `--terminal-success` only for a successful terminal state.

Provider-specific manual states:

| State | Success? | Meaning |
| --- | --- | --- |
| `MANUAL_REQUIRED` | No | Work is ready for a provider action that amplihack does not automate. |
| `BLOCKED_MANUAL_PROVIDER` | No | Required provider tooling, auth, permissions, or APIs are unavailable. |

Both states require `required_next_action`. They keep the final state auditable instead
of claiming success where automation did not run.

## Recipe contract

Recipes use deterministic helpers for stable logic and agent steps for
adaptable judgment:

| Recipe concern | Owner |
| --- | --- |
| Provider classification | `amplihack workflow detect-provider` |
| Tracking-item parsing and creation | `workflow-prep.yaml` |
| Change-request publication | `amplihack workflow change-request publish` |
| Stale change-request cleanup plan | `amplihack workflow cleanup-stale` returns a plan only. `--apply` warns and changes nothing. |
| Final terminal assessment | `amplihack workflow terminal-state` |

## Examples

### GitHub repository

```bash
git remote set-url origin https://github.com/acme/service.git

amplihack workflow detect-provider --format json
```

Expected provider behavior:

```text
provider=GitHub
tracking_items=Automated
change_requests=Automated
stale_cleanup=Automated
```

### Azure DevOps repository

```bash
git remote set-url origin https://dev.azure.com/acme/platform/_git/service

amplihack workflow detect-provider --format json
```

Expected provider behavior:

```text
provider=AzureDevOps
tracking_items=Automated
change_requests=Automated
stale_cleanup=ManualRequired
```

### Local repository

```bash
git remote remove origin

amplihack workflow detect-provider --format json
```

Expected provider behavior:

```text
provider=Manual
tracking_items=ManualRequired
change_requests=ManualRequired
stale_cleanup=ManualRequired
```

## Related documentation

- [Provider-Neutral Workflow Architecture](../concepts/multi-provider-workflow-architecture.md)
- [Provider-Neutral Workflow API](workflow-provider-contract.md)
- [Configure Provider-Neutral Workflows](../howto/configure-provider-neutral-workflows.md)
- [Recipe Simulation Reference](workflow-simulation.md)
