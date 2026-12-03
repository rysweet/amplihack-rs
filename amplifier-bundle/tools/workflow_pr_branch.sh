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
# Fetch mode reports the actual fetch status and sanitised diagnostics on
# stderr, including whether it returns a cached head (and its commit ID).
# Fetch failures leave cached refs available, as in the recipes' recovery path;
# exit zero in fetch mode means the ref was selected, not that it was refreshed.
# exit 0 : resolved or fetch attempted (recovery remains available).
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
    fetch_status=0
    fetch_output="$(git fetch --no-tags --refmap= origin "+${head_ref}:${target_ref}" 2>&1)" || fetch_status=$?
    if [ "$fetch_status" -eq 0 ]; then
        printf 'INFO: head refresh: fetch_status=0 cached_ref=false target_ref=%s\n' "$target_ref" >&2
    else
        cached_ref=false; cached_head=unavailable
        if cached_head="$(git rev-parse --verify --quiet "${target_ref}^{commit}")"; then
            cached_ref=true
        else
            cached_head=unavailable
        fi
        printf 'WARNING: head refresh failed: fetch_status=%s cached_ref=%s cached_head=%s target_ref=%s; continuing with local refs for recovery.\n' \
            "$fetch_status" "$cached_ref" "$cached_head" "$target_ref" >&2
    fi
    # Redact before truncating: cutting a credential first could hide its
    # identifying prefix. Flatten controls so diagnostics cannot forge log lines.
    diagnostics="$(
        set -o pipefail
        printf '%s' "$fetch_output" | LC_ALL=C tr '\r\t' '  ' | LC_ALL=C tr -d '\000-\010\013-\037\177' | LC_ALL=C sed -E \
            -e 's#([A-Za-z][A-Za-z0-9+.-]*://)[^@/[:space:]]+@#\1REDACTED@#g' \
            -e 's#(gh[pousr]_|github_pat_)[A-Za-z0-9_]+#REDACTED_TOKEN#g' \
            -e 's#([Aa]uthorization:).*#\1 REDACTED#' \
            -e 's#([Bb]earer[[:space:]]+)[^[:space:]]+#\1REDACTED#g' \
            -e 's#([?&]([Tt][Oo][Kk][Ee][Nn]|[Pp][Aa][Ss][Ss][Ww][Oo][Rr][Dd]|[Ss][Ii][Gg])=)[^&[:space:]]+#\1REDACTED#g' \
            | tr '\n' ' ' | cut -c 1-2000
    )" || diagnostics='(diagnostics could not be sanitised)'
    [ -z "$diagnostics" ] || printf 'git fetch diagnostics: %s\n' "$diagnostics" >&2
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
