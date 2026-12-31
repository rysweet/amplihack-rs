# Branch protection on main

What a pull request needs before it can merge into `main`. The repository has
no separate git-policy file; this page is the record.

## Required status checks

`main` has classic branch protection that requires these 7 status checks. All
come from GitHub Actions in `.github/workflows/ci.yml`, which runs on every
pull request to `main` with no path filter:

- `Lint & Format`
- `Test`
- `Install Smoke Test`
- `Build x86_64-unknown-linux-gnu`
- `Build aarch64-unknown-linux-gnu`
- `Build x86_64-apple-darwin`
- `Build aarch64-apple-darwin`

## Strict is off

A pull request can merge once required checks pass. Merge `main` into the
branch only to resolve a conflict. The strict policy described in the
[Branch Protection Guard Reference](../reference/branch-protection-guard.md)
does not apply. The required-checks section of the
[CI Pipeline Reference](../reference/ci-pipeline.md#required-checks-and-merge-governance)
lists the same 7 checks.

The guard in `.github/workflows/branch-protection-guard.yml` expects strict
updates. When `BRANCH_PROTECTION_READ_TOKEN` is set, it fails if strict is
off. Without that token it skips the check with a warning.

## Checks that are not required

| Check | Why it is not required |
| --- | --- |
| `GitGuardian Security Checks` | An outside service, not CI. |
| `build`, `deploy` | `docs.yml` runs them only for some paths. |
| `Recipe runner pin ancestry` | It runs on every pull request to `main` (`.github/workflows/recipe-runner-pin.yml` has no path filter), but nobody has added it to branch protection. An administrator can add it by hand. |
| `Release`, `Prune sccache caches` | Skipped by design on pull requests. |

## Rule for CI changes

A required job must keep its name and must run, or be skipped by design, on
every pull request. A job can use step-level `if:` conditions to leave out
work unaffected by the changed files and still report success.
To skip a job, use a job-level `if:`, which reports the
check as "skipped". Never use a workflow-level `paths:` filter for a workflow
that holds a required job: the check then never reports, and every merge
blocks waiting for it.

If you rename or remove a required job, update the branch protection settings
and this page in the same change.
