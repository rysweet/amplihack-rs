---
name: auto-drive-to-merge
title: Auto Drive To Merge Skill
owner: workflow-team
review_schedule: quarterly
description: goal-driven agent loop that gets a pull request merged under the owner's conditions. Each turn reads live state and new guidance, then picks one action; nothing in code ends a run for slow progress.
version: 2.0.0
allowed-tools: ["Read", "Grep", "Glob", "Bash", "Agent", "Edit", "Write"]
user-invocable: true
last_updated: 2026-11-23
doc_type: reference
auto-activation:
  priority: 4
  keywords: ["auto drive to merge", "drive to merge", "drive it to merge", "take it to merge", "land this pr", "all the way to merge", "until crusty is happy", "until it merges"]
---

# Auto Drive To Merge

The goal is to get the pull request merged under the owner's conditions. The
full specification is [Auto-drive Goal Loop](../../../docs/reference/autodrive-goal-loop.md).

Each turn you get a fresh reading: the PR's head, base and merge state, each
check, the review verdicts, whether the base conflicts or changed the PR's
files, the repository's settings, the task text and guidance. You do any
work the turn needs yourself (fix and push, bring the base in, install a host
input, carry out a later task step), then pick one action: the goal's
`review`, `wait` or `merge`, or a shared `continue`, `wait-owner`, `handoff`,
`ready` or `stop`. End your reply with one JSON line:
`{"action": "<word>", "args": {...}, "why": "..."}`.

## Rules

- Read guidance at the start of every turn and before any action expected to
  take more than about five minutes. Later guidance governs over the task text.
  Guidance can narrow what you do, never widen merge authority.
- Bring the base in only when the PR conflicts, the task text asks, or the
  repository requires an up-to-date branch. Use a merge commit. Never rebase,
  amend, squash or force-push. Push through the hooks, with
  `bash "$AMPLIHACK_HOME/amplifier-bundle/tools/workflow_repo_hooks.sh" require-for-push && git push`
  so that a checkout missing them stops with an ERROR before it pushes (#2626).
- A running required check is a wait. Merge when it completes.
- Install a missing host input by the repository's own instructions, from
  `origin/<base>`. No sudo, no system package manager, never touch `~/.claude`
  or `~/.amplihack`.
- Merge authority comes from the drive's top-level captured invocation,
  narrowed by its context and recorded as `goal.merge_authority.effective` in
  the loop's `reading.json`. A nested goal turn's own command line does not
  decide permission; the loop gives each turn run the drive's own authority, so
  the turn run's captured invocation agrees with the reading. `no_merge` and dry run still turn merging off. When
  effective authority is true and the owner's merge conditions are met,
  choose `merge`. Only the loop's merge action merges, with `--match-head-commit`.
- When an authorized turn chooses `ready` and the reading shows the existing
  merge conditions and required outcomes met, the turn's action becomes `merge`
  at the assessed head, and the merge action checks every condition again. When
  GitHub has not settled a condition yet (mergeability `UNKNOWN`, say), the
  action becomes `continue` and the next turn reads again. An unreadable or
  partial reading, or an unmet condition, leaves the submitted action intact.
- With merging off, carry out the task's later steps, then take `ready`.
- Write a PR comment or other message to a person only when the reader has
  something to act on: a push and what changed; the final check result before
  merge or readiness; a question or decision for a named owner; a block the run
  cannot clear; or the merge. Otherwise, write only the turn record. Keep the
  required hand-off comments, answers to rejected outcomes, turn records and
  readings unchanged.
- When the required checks cannot start and each wait returns with nothing
  changed, the run cannot clear the cause: hand off under the hand-off rule,
  naming the owner and the decision.
- Hand off only for a decision that belongs to a named owner, or for a failure
  that keeps repeating that nothing you can do will change, saying which owner
  and what decision. Write it in the journalistic style with literal words.
- When the owner asks the run to stop, commit and push, then take `stop` with
  the continuation note.

## Invocation

```bash
amplihack recipe run auto-drive-to-merge -c pr_number=3129
amplihack recipe run auto-drive-to-merge -c pr_number=3129 -c no_merge=true
```

The `autodrive_budget_*` keys are accepted and ignored.

`autodrive_minor_findings` sets how minor review findings are treated:
`fix_all` (the default), `judge` or `file_all`. Any other value runs as
`fix_all`, and the reading reports it. See [Minor review findings](../../../docs/reference/autodrive-goal-loop.md#minor-review-findings).

```bash
amplihack recipe run auto-drive-to-merge -c pr_number=3129 -c autodrive_minor_findings=judge
```

`autodrive_minor_issues` sets how the filed findings become issues: `each`
(the default, one issue per finding) or `one_per_pr` (one checklist issue per
pull request, found again by a marker in its body). Any other value runs as
`each`, and the reading reports it. See [Grouping filed findings](../../../docs/reference/autodrive-goal-loop.md#grouping-filed-findings).

```bash
amplihack recipe run auto-drive-to-merge -c pr_number=3129 -c autodrive_minor_findings=judge -c autodrive_minor_issues=one_per_pr
```

Set `checks_watch_interval` at launch to change the 120-second interval
between CI reads during `wait`. Give a positive whole number of seconds.
