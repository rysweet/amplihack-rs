#!/usr/bin/env bash
# workflow_worktree_lock.sh: an optional shared lock held while a run's git
# worktree is created or reused (issue #3507).
#
# A host can run a periodic cleanup of build output (for example Cargo
# `target` folders inside git worktrees) that removes a folder only when every
# process able to write it takes a shared lock first. The cleanup holds the
# same lock exclusively from its final checks through the removal. When the
# host sets AMPLIHACK_WORKTREE_LOCK_FILE to the path of that lock file, the
# drive takes a blocking shared `flock` on it before it creates or reuses a
# worktree, and holds it until the worktree is ready for the run's steps.
#
# CONTRACT
#   Sourced:
#     worktree_lock_acquire
#       AMPLIHACK_WORKTREE_LOCK_FILE unset or empty: returns 0 and does
#       nothing. No file is opened and `flock` is not looked up.
#       Set: opens the file read-only and takes a shared lock with one
#       blocking `flock -s`. A busy lock is waited for, never skipped,
#       retried or timed out. Returns 0 holding the lock, or 1 with an error
#       on stderr that gives the variable's name and the path when the file
#       cannot be opened, `flock` is not on PATH, or `flock` fails.
#       Calling it again while the lock is held does nothing.
#     worktree_lock_release
#       Closes the lock's file descriptor. Does nothing when no lock is held.
#       The lock also ends when the shell that took it exits.
#   Executed:
#     workflow_worktree_lock.sh run -- CMD [ARG...]
#       Runs CMD while holding the lock and exits with CMD's status. Unset or
#       empty: runs CMD in place of this shell. Exit 1 when the lock cannot be
#       taken (CMD does not run); exit 2 on a usage error.
#
# The lock file is the host's: it is never created, truncated, written or
# removed here, and its path is used exactly as given. Requires util-linux
# `flock`, so the setting is supported on Linux only.
#
# A child process started while the lock is held inherits its descriptor. A
# git process that detaches itself (auto gc or maintenance) can therefore keep
# the shared lock after the step ends. The host's cleanup then waits longer;
# it never removes output it should not.

WORKTREE_LOCK_FD=""

worktree_lock_acquire() {
    local file="${AMPLIHACK_WORKTREE_LOCK_FILE:-}" fd
    [ -n "$file" ] || return 0
    [ -z "$WORKTREE_LOCK_FD" ] || return 0
    if ! command -v flock >/dev/null 2>&1; then
        printf 'ERROR: AMPLIHACK_WORKTREE_LOCK_FILE is set to %s, but flock is not on PATH; util-linux flock is required to take the shared worktree lock (issue #3507).\n' "$file" >&2
        return 1
    fi
    if ! { exec {fd}<"$file"; } 2>/dev/null; then
        printf 'ERROR: AMPLIHACK_WORKTREE_LOCK_FILE is set to %s, but that file cannot be opened for reading; the host must create it before the run (issue #3507).\n' "$file" >&2
        return 1
    fi
    if ! flock -s "$fd"; then
        exec {fd}<&-
        printf 'ERROR: AMPLIHACK_WORKTREE_LOCK_FILE is set to %s, but flock could not take a shared lock on it (issue #3507).\n' "$file" >&2
        return 1
    fi
    WORKTREE_LOCK_FD="$fd"
}

worktree_lock_release() {
    [ -n "$WORKTREE_LOCK_FD" ] || return 0
    exec {WORKTREE_LOCK_FD}<&-
    WORKTREE_LOCK_FD=""
}

worktree_lock_main() {
    if [ "${1:-}" != run ] || [ "${2:-}" != -- ] || [ "$#" -lt 3 ]; then
        echo "usage: workflow_worktree_lock.sh run -- CMD [ARG...]" >&2
        exit 2
    fi
    shift 2
    [ -n "${AMPLIHACK_WORKTREE_LOCK_FILE:-}" ] || exec "$@"
    worktree_lock_acquire || exit 1
    local rc=0
    "$@" || rc=$?
    worktree_lock_release
    exit "$rc"
}

if [ "${BASH_SOURCE[0]}" = "$0" ]; then
    worktree_lock_main "$@"
fi
