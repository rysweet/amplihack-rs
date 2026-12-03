#!/usr/bin/env bash
# workflow_pr_branch.sh — resolve and fetch a pull request head, for
# workflow-worktree.yaml step-04-setup-worktree's `pr_number` path (#342).
#
# Moved out of that recipe (issue #1808) so it stays under the 400-line brick
# limit without being compressed; see scripts/check-brick-budget.sh.
#
# Usage (executed, never sourced, from inside the repository):
#   workflow_pr_branch.sh <pr_number>
#   workflow_pr_branch.sh fetch <branch> <pr_number> <existing_branch>
#
# stdout : the PR's head branch name, or the fetched local ref, one line.
# Fetch mode preserves existing_branch precedence. Branch heads go into
# refs/remotes/origin/<branch>; pull heads go into refs/amplihack/pull/<N>/head
# so a fork's same-named head never changes the base shared by linked worktrees.
# Fetch failures leave cached refs available, as in the recipes' recovery path.
# exit 0 : resolved.
# exit 1 : invalid arguments or branch, <pr_number> is not a positive integer,
#          `gh` is not on PATH, or gh returned no branch name. Reason on stderr.
#
# SECURITY: <pr_number> must be a positive integer before it reaches gh. This
# rejects arg-injection such as '342 --repo evil/x', '-1' or '$(rm)'. gh's own
# stderr is dropped so auth or token diagnostics never reach the run log; a
# plain error is printed instead. The caller still validates the returned
# name with `git check-ref-format --branch` before using it.

set -u

if [ "${1:-}" = fetch ]; then
    if [ "$#" -ne 4 ] || ! git check-ref-format --branch "$2" >/dev/null 2>&1; then
        echo "ERROR: usage: workflow_pr_branch.sh fetch <branch> <pr_number> <existing_branch>" >&2
        exit 1
    fi
    branch="$2" pr="$3" existing_branch="$4"
    head_ref="refs/heads/$branch"; target_ref="refs/remotes/origin/$branch"
    if [ -z "$existing_branch" ]; then
        if ! [[ "$pr" =~ ^[1-9][0-9]*$ ]]; then
            echo "ERROR: pr_number '$pr' is not a valid positive integer (arg-injection guard)." >&2
            exit 1
        fi
        head_ref="refs/pull/$pr/head"; target_ref="refs/amplihack/pull/$pr/head"
    fi
    git fetch --no-tags --refmap= origin "+${head_ref}:${target_ref}" >&2 2>/dev/null || true
    printf '%s\n' "$target_ref"
    exit 0
fi

pr="${1:-}"
if [ "$#" -ne 1 ] || ! [[ "$pr" =~ ^[1-9][0-9]*$ ]]; then
    echo "ERROR: pr_number '$pr' is not a valid positive integer (arg-injection guard)." >&2
    exit 1
fi
if ! command -v gh >/dev/null 2>&1; then
    echo "ERROR: pr_number is set but the 'gh' CLI is not on PATH." >&2
    exit 1
fi
branch="$(gh pr view "$pr" --json headRefName -q .headRefName 2>/dev/null || true)"
if [ -z "$branch" ]; then
    echo "ERROR: 'gh pr view $pr' returned no branch name (PR not found, no auth, or gh failure)." >&2
    exit 1
fi
printf '%s\n' "$branch"
