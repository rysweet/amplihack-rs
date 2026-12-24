#!/usr/bin/env bash
# workflow_fast_forward_kept.sh - bring a kept branch that holds no work of its
# own up to the base, for default-workflow step 4 (issue #2129).
#
# Usage (executed, never sourced):
#   workflow_fast_forward_kept.sh <worktree_path> <branch> <base_ref>
#
# Fast-forwards <branch>, checked out at <worktree_path>, to <base_ref> only
# when all of these hold: the worktree is clean (untracked files included), the
# branch has no commit outside <base_ref>, and origin/<branch> is absent or
# contained in <base_ref>. Anything else is left as it is. It never fetches,
# pushes, resets or discards.
#
# Exit status: 0, whether or not the branch moved; 2 usage.

set -euo pipefail
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE

[ "$#" -eq 3 ] || { echo "usage: workflow_fast_forward_kept.sh <worktree_path> <branch> <base_ref>" >&2; exit 2; }
wt="$1" branch="$2" base="$3"

[ "$(git -C "$wt" symbolic-ref -q --short HEAD 2>/dev/null)" = "$branch" ] || exit 0
dirty="$(git --no-optional-locks -C "$wt" status --porcelain --untracked-files=all 2>/dev/null)" || exit 0
[ -z "$dirty" ] || exit 0
[ "$(git -C "$wt" rev-list --count "$base..HEAD" 2>/dev/null)" = 0 ] || exit 0
[ "$(git -C "$wt" rev-list --count "HEAD..$base" 2>/dev/null)" != 0 ] || exit 0
if git -C "$wt" rev-parse --verify -q "refs/remotes/origin/$branch^{commit}" >/dev/null 2>&1; then
  git -C "$wt" merge-base --is-ancestor "refs/remotes/origin/$branch" "$base" 2>/dev/null || exit 0
fi
if git -C "$wt" merge -q --ff-only --no-overwrite-ignore "$base" >&2; then
  echo "INFO: fast-forwarded kept branch '$branch' to $base (issue #2129)." >&2
else
  echo "WARNING: kept branch '$branch' could not be fast-forwarded to $base; left as it is." >&2
fi
