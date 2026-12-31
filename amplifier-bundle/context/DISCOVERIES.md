# DISCOVERIES.md

This file documents non-obvious problems, solutions, and patterns discovered during development. It serves as a living knowledge base.

## Checking work after transcript compaction

A compacted summary can omit work that the session completed. If a stop
check reports missing work, compare the summary with the original request,
the branch and the pull request before assuming a step was skipped.

The pre-compact hook saves the original request if needed. It appends the
transcript path and byte count to `logs/compaction_metadata.jsonl` under the
session directory. For an append-only transcript, the first `transcript_bytes`
bytes give the conversation up to that compaction. If the length is unavailable,
the record alone cannot establish what the conversation contained.

Check the actual state as well:

- CI status via `gh pr view --json statusCheckRollup`
- PR mergeability via `gh pr view --json mergeable`
- Branch currency via `git rev-list --count HEAD..origin/main`

A summary alone cannot prove that a check failed or that a pull request is ready.
