# Tracking Item Idempotency Reference

> [Home](../index.md) > Reference > Tracking Item Idempotency

Step 03 in [workflow-prep.yaml](../../amplifier-bundle/recipes/workflow-prep.yaml)
uses `remote_host_type` to select the tracking system. To reuse a specific
issue, supply `issue_number` in the recipe context.

## Idempotency order

[Strict delivery](workflow-delivery-inputs.md) requires the specified issue
to be confirmed in its own repository. If validation fails, the step stops
without substituting another issue or creating one. In ordinary runs the
recipe tries reuse before creation, with a local fallback.

## Provider behavior

| Provider | Reuse | Create | Unavailable path |
| --- | --- | --- | --- |
| GitHub | Validated issue or exact title match. | `gh issue create` only with `create_issue=true`. | Local tracking. |
| Azure DevOps | Numeric `issue_number`, or a task reference verified by `az boards work-item show`. | `az boards work-item create` when configured. | Local tracking. |
| Other | No remote lookup. | Local reference. | No remote calls. |

## Current GitHub behaviour in step 03

The GitHub helpers apply the following rules.

- An explicit `issue_number` or a validated `#N` is reused first.
- Without `create_issue=true`, step 03 returns local tracking and makes no
  GitHub write.
- With it, step 03 reuses an open issue whose title is exactly the task
  title, and otherwise creates one with bounded retries on rate limits
  (at least 60 s plus jitter between creates on a secondary limit), falling
  back to local tracking when the time budget runs out or when it cannot
  check for an existing issue.

The [Tracking Issue Selection Reference](workflow-tracking-issue-selection.md)
has the details, including the `AMPLIHACK_ISSUE_BACKOFF_*` variables.

## Output

The step writes the selected issue URL, work item URL, `AB#N` reference or
local metadata to `issue_creation`. [Step 03b](workflow-issue-extraction.md)
extracts the number or retains the full local tracking reference.

## Related documentation

- [Tracking Issue Selection Reference](workflow-tracking-issue-selection.md) - how the current step-03 recipe chooses a GitHub tracking issue
- [Provider-Neutral Workflow API](workflow-provider-contract.md)
- [Multi-Provider Workflow Reference](multi-provider-workflow.md)
- [Configure Provider-Neutral Workflows](../howto/configure-provider-neutral-workflows.md)
