# Merge Flow Reference

> [Home](../index.md) > Reference > Merge Flow

[Branch protection on main](../contributing/branch-protection.md) allows a
green pull request to merge even when `main` has advanced. Merge `main` into
the branch only to resolve a real conflict.

`main` is protected by 7 required status checks (see [CI Pipeline](ci-pipeline.md)):
`Lint & Format`, `Test`, `Install Smoke Test`, and the four `Build <target>` legs.

## Why not a GitHub merge queue?

A GitHub merge queue would let several PRs line up and merge in order without each
one needing a manual update first, but it is **not available for this repository**.
Merge queue is offered only for repositories owned by an **organization**;
`rysweet/amplihack-rs` is owned by a personal user account, so the REST API rejects
a `merge_queue` ruleset rule regardless of plan or visibility. See
[Managing a merge queue](https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/configuring-pull-request-merges/managing-a-merge-queue)
("available for public repositories … owned by an organization").

If this repository is ever transferred to an organization, a merge queue can be
enabled then. The CI workflow already triggers on the `merge_group` event, so no
workflow change would be needed at that point.

## Merge flow for contributors and agents

Wait until all required checks pass. If you resolve a conflict, wait for the
checks on the updated head before squash-merging.

```bash
gh pr merge <number> --squash
```

Do **not** use `gh pr merge --admin` or `--no-verify`.
