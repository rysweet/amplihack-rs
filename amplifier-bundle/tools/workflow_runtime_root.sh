#!/usr/bin/env bash
# workflow_runtime_root.sh — print and create the per-branch runtime root for
# workflow-worktree.yaml step-04-setup-worktree.
#
# Moved out of that recipe (issue #1808) so it stays under the 400-line brick
# limit without being compressed; see scripts/check-brick-budget.sh.
#
# Usage (executed, never sourced):
#   workflow_runtime_root.sh <branch_name>
#
# The root is $AMPLIHACK_RUNTIME_ROOT when that is set, otherwise
# $XDG_RUNTIME_DIR/amplihack-runtime/<branch_name>, otherwise
# ${TMPDIR:-/tmp}/amplihack-runtime-<uid>/<branch_name>, so two users of one
# host never share a folder (issue #1995). The locks, reflection, logs, metrics
# and provenance folders are created under it.
#
# A given $AMPLIHACK_RUNTIME_ROOT is used as it is given: missing folders are
# made and nothing that exists is changed. In a folder that this tool chooses,
# each folder, from the amplihack-runtime one down, is mode 700, and one that is
# a symlink or that another user owns is refused.
#
# stdout : the runtime root, one line.
# exit 0 : the folders exist.
# exit 1 : no branch name was given, or a folder could not be created or, when
#          chosen by this tool, is not this user's own.

set -u

branch="${1:-}"
if [ "$#" -ne 1 ] || [ -z "$branch" ]; then
    echo "ERROR: usage: workflow_runtime_root.sh <branch_name>" >&2
    exit 1
fi
case "/$branch/" in
    */../*) echo "ERROR: branch name '$branch' holds a '..' component" >&2; exit 1 ;;
esac

private_dir() {
    if [ ! -L "$1" ]; then
        [ -d "$1" ] || mkdir -p -- "$1" || exit 1
        [ ! -L "$1" ] && [ -O "$1" ] && chmod 700 "$1" && return 0
    fi
    echo "ERROR: runtime folder '$1' is a symlink or not this user's own (issue #1995)" >&2
    exit 1
}

root="${AMPLIHACK_RUNTIME_ROOT:-}"
if [ -n "$root" ]; then
    for folder in locks reflection logs metrics provenance; do
        mkdir -p -- "$root/$folder" || exit 1
    done
else
    umask 077
    if [ -n "${XDG_RUNTIME_DIR:-}" ]; then
        root="${XDG_RUNTIME_DIR}/amplihack-runtime"
    else
        root="${TMPDIR:-/tmp}"
        root="${root%/}/amplihack-runtime-$(id -u)"
    fi
    private_dir "$root"
    rest="$branch/"
    while [ -n "$rest" ]; do
        part="${rest%%/*}"
        rest="${rest#*/}"
        [ -n "$part" ] || continue
        root="$root/$part"
        private_dir "$root"
    done
    for folder in locks reflection logs metrics provenance; do
        private_dir "$root/$folder"
    done
fi

printf '%s\n' "$root"
