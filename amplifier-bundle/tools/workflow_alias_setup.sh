#!/usr/bin/env bash
# Create or reuse a caller-branch alias for workflow-worktree step 4 (#1762).
# Usage: workflow_alias_setup.sh <worktree> <alias> <branch> <start_ref> <main_repo>
# Ordinary aliases track origin/<branch>. Pull-head aliases stay untracked and
# store branch.<alias>.amplihack-publish-branch for workflow_remote_branch.sh.
# Reuse requires a clean checkout at its registered path with no commits beyond
# start_ref, then fast-forwards it. Creation uses worktree add -b so a concurrent
# creator fails without removing anything. No fetch or push occurs here.
set -euo pipefail
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE
[ "$#" -eq 5 ] || { echo "usage: workflow_alias_setup.sh <worktree> <alias> <branch> <start_ref> <main_repo>" >&2; exit 2; }
wt="$1" alias="$2" branch="$3" start_ref="$4" main="$5"
here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
if git show-ref --verify --quiet "refs/heads/$alias"; then
  if [ ! -f "$here/workflow_alias_reuse.sh" ]; then
    echo "ERROR: $here/workflow_alias_reuse.sh not found; cannot check alias '$alias' before reusing it (issue #1762)." >&2
    exit 1
  fi
  bash "$here/workflow_alias_reuse.sh" "$wt" "$alias" "$branch" "$start_ref"
else
  root_helper="$here/workflow_worktree_root.sh"
  if [ -f "$root_helper" ]; then
    bash "$root_helper" assert-not-nested "$wt" "$main"
  fi
  if [ "$start_ref" = "refs/remotes/origin/$branch" ]; then
    git worktree add --track -b "$alias" -- "$wt" "$start_ref" >&2
  else
    git worktree add --no-track -b "$alias" -- "$wt" "$start_ref" >&2
  fi
fi
# Persist after either successful path, including aliases from older runs.
# This names a destination only; it creates no refs/remotes/origin/* or upstream.
if [ "$start_ref" != "refs/remotes/origin/$branch" ]; then
  git config --local "branch.$alias.amplihack-publish-branch" "$branch"
fi
