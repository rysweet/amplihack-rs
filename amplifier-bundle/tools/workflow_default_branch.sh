#!/usr/bin/env bash
# workflow_default_branch.sh - whether <branch> is a default branch of the
# repository at <dir> (issue #1791). The alias planner and the remote branch
# resolver both ask here, so they cannot disagree.
#
# Usage (executed, never sourced):
#   workflow_default_branch.sh <dir> <branch>
#
# A default branch is main, master, the target of refs/remotes/origin/HEAD, or
# develop when origin/HEAD does not resolve.
#
# It only reads. Exit status: 0 default branch; 1 not; 2 usage.

set -euo pipefail
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE

if [ "$#" -ne 2 ] || [ ! -d "$1" ] || [ -z "$2" ]; then
  echo "usage: workflow_default_branch.sh <dir> <branch>" >&2
  exit 2
fi
dir="$1" branch="$2"

case "$branch" in main|master) exit 0 ;; esac
origin_head="$(git -C "$dir" symbolic-ref -q refs/remotes/origin/HEAD 2>/dev/null || true)"
[ "refs/remotes/origin/$branch" != "$origin_head" ] || exit 0
[ "$branch" = develop ] \
  && ! git -C "$dir" rev-parse --verify -q "refs/remotes/origin/HEAD^{commit}" >/dev/null 2>&1
