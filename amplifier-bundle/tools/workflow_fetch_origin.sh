#!/usr/bin/env bash
# Fetch the base and optional working branch for worktree preparation.
# Usage: workflow_fetch_origin.sh [base_branch] [working_branch] [fallbacks]
# The fallback list defaults to "master develop". Callers with a different
# base-selection order pass their own list. An explicit base takes precedence.
# Remote HEAD discovery works before its tracking ref exists locally.
#
# Base fetches retain three attempts with the existing 1 s and 2 s delays.
# Failed fetches leave cached refs available to the caller's recovery path.
# Output goes to stderr; the helper always returns zero.

set -u

base="${1:-${RECIPE_VAR_base_branch:-}}"
branch="${2:-}"
fallbacks="${3-master develop}"
head=""
if [ -z "$base" ]; then
    head="$(git symbolic-ref -q --short refs/remotes/origin/HEAD 2>/dev/null || true)"
    if [ -z "$head" ] || ! git rev-parse --verify --quiet "${head}^{commit}" >/dev/null; then
        discovered="$(git ls-remote --symref origin HEAD 2>/dev/null)" || discovered=""
        head="$(printf '%s\n' "$discovered" | awk '$1 == "ref:" && $3 == "HEAD" { sub(/^refs\/heads\//, "", $2); print "origin/" $2; exit }')"
    fi
    base="${head#origin/}"
    if [ -z "$base" ]; then
        for candidate in $fallbacks; do
            remote_ref="$(git ls-remote --exit-code --heads origin "refs/heads/$candidate" 2>/dev/null)"; lookup_status=$?
            if { [ "$lookup_status" -eq 0 ] && [ -n "$remote_ref" ]; } ||
                git rev-parse --verify --quiet "refs/remotes/origin/${candidate}^{commit}" >/dev/null; then
                base="$candidate"
                break
            fi
        done
    fi
fi

if [ -n "$base" ]; then
    max_attempts=3
    delay=1
    for attempt in 1 2 3; do
        if git fetch --no-tags origin "+refs/heads/${base}:refs/remotes/origin/${base}" >&2; then
            if [ "$head" = "origin/$base" ]; then
                git symbolic-ref refs/remotes/origin/HEAD "refs/remotes/origin/$base"
            fi
            break
        else
            status=$?
        fi
        if [ "$attempt" -lt "$max_attempts" ]; then
            echo "WARNING: git fetch origin failed (exit ${status}); retrying (${attempt}/${max_attempts})." >&2
            sleep "$delay"
            delay=$((delay * 2))
            continue
        fi
        echo "WARNING: git fetch origin failed after ${max_attempts} attempts (exit ${status}); continuing with local refs." >&2
    done
else
    echo "WARNING: could not discover a remote base; continuing with local refs." >&2
fi

if [ -n "$branch" ] && [ "$branch" != "$base" ]; then
    git fetch --no-tags origin "+refs/heads/${branch}:refs/remotes/origin/${branch}" >&2 ||
        echo "WARNING: could not fetch the working branch; continuing with local refs." >&2
fi
exit 0
