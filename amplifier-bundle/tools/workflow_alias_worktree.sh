#!/usr/bin/env bash
# workflow_alias_worktree.sh - act on the answer of
# workflow_caller_branch_alias.sh for default-workflow step 4 (issue #1790).
#
# Usage (executed, never sourced, from the caller repository):
#   workflow_alias_worktree.sh <reuse|create> <worktree_path> <alias> <branch> <main_repo_path>
#
# reuse  : workflow_alias_reuse.sh checks the alias and fast-forwards it.
# create : `git worktree add --track -b <alias> ... origin/<branch>`, so a
#          concurrent create fails and removes nothing (issue #1762).
#
# Exit status: 0 done; 1 stop (the reason is on stderr); 2 usage.

set -euo pipefail
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE

[ "$#" -eq 5 ] || { echo "usage: workflow_alias_worktree.sh <reuse|create> <worktree_path> <alias> <branch> <main_repo_path>" >&2; exit 2; }
action="$1" wt="$2" alias_name="$3" branch="$4" main="$5"
tools="$(dirname "$0")"

refuse() {
  echo "ERROR: cannot set up an alias worktree for '$branch': $1 (issue #1762)." >&2
  exit 1
}
[ "${alias_name#"$branch--wt-"}" != "$alias_name" ] \
  && git check-ref-format --branch "$alias_name" >/dev/null 2>&1 \
  || refuse "'$alias_name' is not an alias of it"

case "$action" in
  reuse)
    [ -f "$tools/workflow_alias_reuse.sh" ] || {
      echo "ERROR: $tools/workflow_alias_reuse.sh not found; cannot check alias '$alias_name' before reusing it (issue #1762)." >&2
      exit 1
    }
    bash "$tools/workflow_alias_reuse.sh" "$wt" "$alias_name" "$branch" ;;
  create)
    ! git show-ref --verify --quiet "refs/heads/$alias_name" || {
      echo "ERROR: alias '$alias_name' exists but is not checked out at $wt; another run may be creating it. Wait for that run to finish, then re-run (issue #1762)." >&2
      exit 1
    }
    if [ -f "$tools/workflow_worktree_root.sh" ]; then
      bash "$tools/workflow_worktree_root.sh" assert-not-nested "$wt" "$main" || exit 1
    fi
    git worktree add --track -b "$alias_name" -- "$wt" "origin/$branch" >&2 ;;
  *) refuse "unknown action '$action'" ;;
esac
