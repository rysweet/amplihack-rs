#!/usr/bin/env bash
# workflow_worktree_sweep.sh — leak-proof, self-healing worktree lifecycle helper
# for the default-workflow (issue #840).
#
# The idempotent reuse/reset/recreate state machine in workflow-worktree.yaml
# already prevents the original "cannot delete branch X used by worktree at PATH"
# collision. This helper closes the two remaining acceptance criteria of #840:
#
#   sweep <repo_path>
#       Best-effort orphan sweep, run under a per-repository lock (see
#       sweep_locked below). Runs `git worktree prune`, then for each
#       registered worktree under <repo_path>/worktrees/ that is BOTH stale
#       (directory mtime older than AMPLIHACK_WORKTREE_STALE_SECS) AND carries
#       no unmerged meaningful commits (rev-list --count BASE..HEAD == 0), it
#       removes the worktree directory and its branch so a re-run converges.
#       Stale-but-unmerged worktrees are archived (never destroyed); fresh
#       worktrees, and any worktree with uncommitted or untracked files
#       (#1560), are left untouched. A branch whose changes are already in the
#       base (squash or rebase merge) counts as merged. It also adds
#       `/worktrees/` to the repository's info/exclude, so the task worktrees it
#       keeps never show up as untracked files (#1494). Always exits 0 — a
#       sweep failure must never abort setup.
#
#   cleanup_on_failure <repo_path> <branch>
#       Tear down THIS run's worktree+branch after a failed/aborted run, but
#       only AFTER archiving any unique commits to the local ref
#       refs/amplihack-archive/<branch>. Never destroys unmerged meaningful
#       work. Takes no sweep lock. Exits 0, or 2 when git cannot list the
#       worktrees, in which case nothing is archived or removed (#3843).
#
# The sweep never contacts a remote; archive refs are local to this clone
# (#2061). It uses no credentials and never runs the repository's hooks for
# remote updates, so a sweep costs only local git commands.
#
# Sweep lock (#2061): the `sweep` subcommand holds a non-blocking flock on
# <common git dir>/amplihack-worktree-sweep.lock, shared by the main checkout
# and every linked worktree. A second sweep of the same repository logs
# `sweep skipped: lock held: <path>` and exits 0 without acting. There is no
# wait, timeout or retry. When flock is missing or the lock cannot be used the
# sweep warns and runs unlocked.
#
# This is a self-contained brick: it is safe to `source` (it only defines
# functions until invoked — the strict-mode block below is guarded to apply
# only on direct execution, so sourcing never leaks `set`/`IFS`) and safe to
# run as a CLI. It depends on git and POSIX coreutils; util-linux `flock` is
# optional (used for the sweep lock when present). A missing helper
# is a graceful no-op at the call site, so callers guard the invocation with
# `-f`/`|| true` (per #829 precedent).
#
# Env knobs:
#   AMPLIHACK_WORKTREE_STALE_SECS   Staleness threshold in seconds (default
#                                   86400). Validated ^[0-9]+$; anything else
#                                   falls back to the default.
#   AMPLIHACK_WORKTREE_BASE_REF     Base ref for the unmerged-diff gate. When
#                                   unset the helper resolves, in order,
#                                   origin/HEAD -> origin/main -> origin/master
#                                   -> main -> master.

# Strict mode applies only when this file is executed directly, so `source`-ing
# it is genuinely side-effect-free (it just defines functions, with no leaking
# `set`/`IFS` into the caller's shell). When run as a CLI the guard is true and
# strict mode is in force for the whole run.
if [ "${BASH_SOURCE[0]}" = "${0}" ]; then
    set -euo pipefail
    IFS=$'\n\t'
fi

readonly DEFAULT_STALE_SECS=86400
readonly ARCHIVE_NS="refs/amplihack-archive"

log_info() { printf 'INFO: %s\n' "$*" >&2; }
log_warn() { printf 'WARN: %s\n' "$*" >&2; }

# stale_threshold — echo the validated staleness threshold (seconds).
stale_threshold() {
    local raw="${AMPLIHACK_WORKTREE_STALE_SECS:-}"
    if [[ "$raw" =~ ^[0-9]+$ ]]; then
        printf '%s\n' "$raw"
    else
        if [ -n "$raw" ]; then
            log_warn "AMPLIHACK_WORKTREE_STALE_SECS='$raw' is not a non-negative integer; using ${DEFAULT_STALE_SECS}."
        fi
        printf '%s\n' "$DEFAULT_STALE_SECS"
    fi
}

# dir_mtime <path> — echo the directory mtime as epoch seconds (portable).
dir_mtime() {
    local path="$1"
    stat -c %Y "$path" 2>/dev/null || stat -f %m "$path" 2>/dev/null || printf '0\n'
}

# valid_branch_name <branch> — reject option-injection / traversal in a branch arg.
valid_branch_name() {
    local b="$1"
    case "$b" in
        -*|*..*) return 1 ;;
    esac
    [[ "$b" =~ ^[A-Za-z0-9._/-]+$ ]]
}

# resolve_base_ref <repo> — echo a base ref usable for the unmerged-diff gate,
# or nothing (and return 1) when none can be resolved. Conservative by design:
# an unresolved base means we cannot prove a worktree is merged, so callers MUST
# preserve the worktree in that case.
resolve_base_ref() {
    local repo="$1" candidate
    candidate="${AMPLIHACK_WORKTREE_BASE_REF:-}"
    if [ -n "$candidate" ] && git -C "$repo" rev-parse --verify --quiet "${candidate}^{commit}" >/dev/null 2>&1; then
        printf '%s\n' "$candidate"
        return 0
    fi
    candidate="$(git -C "$repo" symbolic-ref -q --short refs/remotes/origin/HEAD 2>/dev/null || true)"
    if [ -n "$candidate" ] && git -C "$repo" rev-parse --verify --quiet "${candidate}^{commit}" >/dev/null 2>&1; then
        printf '%s\n' "$candidate"
        return 0
    fi
    local ref
    for ref in origin/main origin/master main master; do
        if git -C "$repo" rev-parse --verify --quiet "${ref}^{commit}" >/dev/null 2>&1; then
            printf '%s\n' "$ref"
            return 0
        fi
    done
    return 1
}

# commits_ahead <repo> <base> <committish> — echo count of commits on
# <committish> not reachable from <base>. Echoes a large sentinel on error so
# the caller treats an unknown state as "has unmerged work" (preserve).
commits_ahead() {
    local repo="$1" base="$2" tip="$3"
    git -C "$repo" rev-list --count "${base}..${tip}" 2>/dev/null || printf '1\n'
}

# content_merged <repo> <base> <branch> — true when <branch>'s changes are
# already in <base> even though its commits are not, as after a squash or rebase
# merge. Without this, a kept task worktree whose PR was squash-merged looks
# unmerged forever. Two tests, either is enough:
#   - merging <branch> into <base> would change nothing (`git merge-tree
#     --write-tree`, git 2.38+);
#   - a commit on <base> since the merge base carries <branch>'s whole diff
#     (same `git patch-id --stable`), as a squash commit does. This still holds
#     after later commits on <base> edit the same lines, when merge-tree reports
#     a conflict. The search is bounded to the last 2000 commits.
# On any error the branch counts as unmerged.
content_merged() {
    local repo="$1" base="$2" branch="$3" merged base_tree mb pid
    if merged="$(git -C "$repo" merge-tree --write-tree "$base" "$branch" 2>/dev/null)"; then
        merged="${merged%%$'\n'*}"
        base_tree="$(git -C "$repo" rev-parse --verify --quiet "${base}^{tree}" 2>/dev/null || true)"
        if [ -n "$merged" ] && [ "$merged" = "$base_tree" ]; then
            return 0
        fi
    fi
    mb="$(git -C "$repo" merge-base "$base" "$branch" 2>/dev/null)" || return 1
    pid="$(git -C "$repo" diff "$mb" "$branch" 2>/dev/null | git -C "$repo" patch-id --stable 2>/dev/null)" || return 1
    pid="${pid%% *}"
    [ -n "$pid" ] || return 1
    git -C "$repo" log -p --max-count=2000 --format='commit %H' "${mb}..${base}" 2>/dev/null \
        | git -C "$repo" patch-id --stable 2>/dev/null \
        | awk -v p="$pid" '$1 == p { found = 1 } END { exit !found }'
}

# archive_branch <repo> <branch> <sha> — record <sha> under the local archive
# namespace so unique work stays reachable after a prune. Local only (#2061):
# no remote is contacted. Writes nothing when the ref already holds <sha>, so
# the reflog does not grow on every sweep. The update is a compare-and-swap
# against the value just read, because cleanup_on_failure runs unlocked and may
# overlap a sweep. Returns 0 when the archive was created or is already
# current, and 1 when <sha> is malformed, the existing archive is not an
# ancestor of <sha>, or the local update fails; callers keep the worktree on 1.
archive_branch() {
    local repo="$1" branch="$2" sha="$3"
    local ref="${ARCHIVE_NS}/${branch}" current now err
    if [[ ! "$sha" =~ ^[0-9a-f]{40}([0-9a-f]{24})?$ ]]; then
        log_warn "Refusing to archive '${branch}': '${sha}' is not a full object name."
        return 1
    fi
    current="$(git -C "$repo" rev-parse --verify --quiet "$ref" 2>/dev/null || true)"
    if [ "$current" = "$sha" ]; then
        log_info "archive ${ref} already current at ${sha}"
        return 0
    fi
    # Only move an archive forward. Moving it to a commit that does not contain
    # the archived one (a reused or rewritten branch name) would leave the old
    # work unreachable, and since #2061 there is no remote copy.
    if [ -n "$current" ] && ! git -C "$repo" merge-base --is-ancestor "$current" "$sha" 2>/dev/null; then
        log_warn "Keeping ${ref} at ${current}: '${branch}' (${sha}) does not contain it; not archived."
        return 1
    fi
    if err="$(git -C "$repo" update-ref -m "amplihack worktree archive" "$ref" "$sha" "${current:-}" 2>&1)"; then
        log_info "Archived '${branch}' (${sha}) to ${ref}."
        return 0
    fi
    # Another process may have written the same value between the read and
    # the compare-and-swap; that is success.
    now="$(git -C "$repo" rev-parse --verify --quiet "$ref" 2>/dev/null || true)"
    if [ "$now" = "$sha" ]; then
        log_info "archive ${ref} already current at ${sha}"
        return 0
    fi
    log_warn "Could not archive '${branch}' to ${ref} locally.${err:+ git: $(printf '%s' "$err" | tr '\n' ' ')}"
    return 1
}

# remove_worktree_and_branch <repo> <path> <branch> — destructive teardown,
# ordered worktree-first so the branch is no longer checked out when deleted
# (this ordering is what prevents the #840 'branch used by worktree' error).
remove_worktree_and_branch() {
    local repo="$1" path="$2" branch="$3"
    if [ -n "$path" ]; then
        git -C "$repo" worktree remove --force -- "$path" >/dev/null 2>&1 \
            || rm -rf -- "$path" 2>/dev/null \
            || log_warn "Could not fully remove worktree directory '${path}'."
        # Issue #2039: remove the worktree's pre-commit target through the
        # single audited entry point; best effort, never an rm here.
        command -v amplihack >/dev/null 2>&1 && amplihack cleanup --apply --worktree-target "$path" >/dev/null || true
    fi
    git -C "$repo" worktree prune >/dev/null 2>&1 || true
    if [ -n "$branch" ] && git -C "$repo" show-ref --verify --quiet "refs/heads/${branch}"; then
        git -C "$repo" branch -D -- "$branch" >/dev/null 2>&1 \
            || log_warn "Could not delete branch '${branch}'."
    fi
}

# within_worktrees_dir <repo> <path> — true only when <path> is strictly
# contained under <repo>/worktrees/ after symlink/.. resolution. Containment
# guard: destructive ops never escape the managed worktrees/ subtree.
#
# Issue #1808: with AMPLIHACK_WORK_ROOT_EXPLICIT=1 worktrees live under
# <work root>/worktrees/<repo>-<hash> (workflow_worktree_root.sh base), so that
# base counts as managed too.
within_worktrees_dir() {
    local repo="$1" path="$2" base resolved ext helper
    base="$(cd "$repo" 2>/dev/null && pwd -P)/worktrees" || return 1
    resolved="$(cd "$path" 2>/dev/null && pwd -P)" || return 1
    case "$resolved" in
        "$base"/?*) return 0 ;;
    esac
    helper="$(dirname -- "${BASH_SOURCE[0]}")/workflow_worktree_root.sh"
    if [ -f "$helper" ] && ext="$(bash "$helper" base "$repo" 2>/dev/null)" && [ -n "$ext" ] \
        && ext="$(cd "$ext" 2>/dev/null && pwd -P)"; then
        case "$resolved" in
            "$ext"/?*) return 0 ;;
        esac
    fi
    return 1
}

# sweep <repo_path> — best-effort orphan sweep. Always returns 0.
sweep() {
    local repo="${1:-}"
    if [ -z "$repo" ] || [ ! -d "$repo" ]; then
        log_warn "sweep: repo_path '${repo}' is not a directory; nothing to do."
        return 0
    fi
    if ! git -C "$repo" rev-parse --is-inside-work-tree >/dev/null 2>&1; then
        log_warn "sweep: '${repo}' is not a git work tree; nothing to do."
        return 0
    fi

    git -C "$repo" worktree prune >/dev/null 2>&1 || true
    exclude_worktrees_dir "$repo"

    local threshold base now
    threshold="$(stale_threshold)"
    now="$(date +%s)"
    base="$(resolve_base_ref "$repo" || true)"

    # Parse registered worktrees from porcelain (never scrape `ls`).
    # Enumerate via: git worktree list --porcelain
    local wt_path="" wt_branch=""
    local porcelain
    porcelain="$(git -C "$repo" worktree list --porcelain 2>/dev/null || true)"

    local line
    while IFS= read -r line; do
        case "$line" in
            "worktree "*)
                wt_path="${line#worktree }"
                wt_branch=""
                ;;
            "branch refs/heads/"*)
                wt_branch="${line#branch refs/heads/}"
                ;;
            "")
                _sweep_consider "$repo" "$wt_path" "$wt_branch" "$threshold" "$now" "$base"
                wt_path=""
                wt_branch=""
                ;;
        esac
    done <<EOF
${porcelain}

EOF
    return 0
}

# has_uncommitted_work <path> — true when the worktree has uncommitted or
# untracked files. That work is in no commit, so the commits-ahead gate cannot
# see it, and such a worktree is never removed (issue #1560). When in doubt,
# keep: a status that cannot be read counts as dirty, and so does a directory
# that is not a worktree root, because git would report the enclosing
# repository's status for it instead. `--no-optional-locks` keeps the probe from
# rewriting the index under index.lock, which would make a concurrent `git add`
# in that (possibly live) worktree fail.
has_uncommitted_work() {
    local path="$1" real top out
    real="$(cd "$path" 2>/dev/null && pwd -P)" || return 0
    top="$(git -C "$path" rev-parse --show-toplevel 2>/dev/null)" || return 0
    top="$(cd "$top" 2>/dev/null && pwd -P)" || return 0
    [ "$top" = "$real" ] || return 0
    out="$(git --no-optional-locks -C "$path" status --porcelain --untracked-files=normal 2>/dev/null)" || return 0
    [ -n "$out" ]
}

# common_git_dir <repo> — print the absolute, symlink-resolved common git dir
# of <repo>, so the main checkout and every linked worktree print the same
# string. Prints nothing and returns 1 on failure. GIT_DIR, GIT_WORK_TREE and
# GIT_COMMON_DIR are cleared so an exported value (e.g. from a hook) cannot
# point the exclude write or the sweep lock at another repository (#2335 R5).
common_git_dir() {
    local repo="$1" common
    common="$(env -u GIT_DIR -u GIT_WORK_TREE -u GIT_COMMON_DIR \
        git -C "$repo" rev-parse --git-common-dir 2>/dev/null)" || return 1
    [ -n "$common" ] || return 1
    case "$common" in /*) ;; *) common="${repo}/${common}" ;; esac
    (cd -- "$common" 2>/dev/null && pwd -P) || return 1
}

# exclude_worktrees_dir <repo> — add `/worktrees/` and amplihack's runtime
# paths to the repository's info/exclude (shared by all its worktrees; no
# tracked file changes). Task worktrees under <repo>/worktrees/ are kept rather
# than deleted (#1494, #1560), and untracked they would fail every clean-status
# gate on the main checkout and invite `git add -A` to stage them. The runtime
# paths (#2335) are written here, at step-04 worktree setup, so every worktree
# created or adopted afterwards is covered before the indexer or an agent's
# `git add -A` sees its files. Idempotent; best-effort; never writes through a
# symlinked info/ or info/exclude.
#
# The runtime list lives only in workflow_runtime_artifacts.sh beside this
# file. It is sourced in a subshell, so its `set -euo pipefail` cannot leak
# into a shell that sources this sweep.
exclude_worktrees_dir() {
    local repo="$1" common exclude_file info helper
    common="$(common_git_dir "$repo")" || return 0
    info="${common}/info"
    exclude_file="${info}/exclude"
    if [ -L "$info" ] || [ -L "$exclude_file" ]; then
        log_warn "Not writing exclusions through a symlink: ${exclude_file}."
        return 0
    fi
    if ! { [ -f "$exclude_file" ] && grep -qxF '/worktrees/' "$exclude_file" 2>/dev/null; }; then
        if mkdir -p "$info" 2>/dev/null; then
            # End an unterminated last line first, or the user's last rule and ours merge.
            local entry='/worktrees/'$'\n'
            if [ -s "$exclude_file" ] && [ -n "$(tail -c1 "$exclude_file" 2>/dev/null)" ]; then
                entry=$'\n'"$entry"
            fi
            { printf '%s' "$entry" >> "$exclude_file"; } 2>/dev/null \
                || log_warn "Could not add /worktrees/ to ${exclude_file}."
        else
            log_warn "Could not create ${info}."
        fi
    fi
    helper="$(dirname -- "${BASH_SOURCE[0]}")/workflow_runtime_artifacts.sh"
    if [ ! -f "$helper" ]; then
        log_warn "Missing ${helper}: amplihack runtime paths were not added to ${exclude_file}; the step-15 and step-16 preflights add them later (#2335)."
        return 0
    fi
    # shellcheck source=workflow_runtime_artifacts.sh
    if ! ( . "$helper" && _amplihack_exclude_runtime_paths "$repo" ); then
        log_warn "Could not load ${helper}: amplihack runtime paths were not added to ${exclude_file} (#2335)."
    fi
    return 0
}

# _sweep_consider <repo> <path> <branch> <threshold> <now> <base>
# Evaluate one registered worktree and act on it. Best-effort throughout.
_sweep_consider() {
    local repo="$1" path="$2" branch="$3" threshold="$4" now="$5" base="$6"
    [ -n "$path" ] || return 0
    [ -d "$path" ] || return 0
    # Containment: only ever touch worktrees under <repo>/worktrees/. This skips
    # the primary checkout and any sibling/external worktree.
    within_worktrees_dir "$repo" "$path" || return 0

    local mtime age
    mtime="$(dir_mtime "$path")"
    age=$(( now - mtime ))
    if [ "$age" -lt "$threshold" ]; then
        log_info "Keeping fresh worktree '${path}' (age ${age}s < ${threshold}s)."
        return 0
    fi
    if has_uncommitted_work "$path"; then
        log_warn "Keeping worktree '${path}': it has uncommitted or untracked changes (#1560)."
        return 0
    fi

    # Unmerged-diff safety gate. Without a resolvable base we cannot prove the
    # worktree is merged, so we preserve it.
    if [ -z "$branch" ]; then
        log_warn "Keeping detached/branchless stale worktree '${path}' (cannot evaluate merge state)."
        return 0
    fi
    if [ -z "$base" ]; then
        log_warn "Keeping stale worktree '${path}' — no base ref resolved to prove it is merged."
        return 0
    fi

    local ahead sha
    ahead="$(commits_ahead "$repo" "$base" "$branch")"
    if [ "$ahead" -gt 0 ] && content_merged "$repo" "$base" "$branch"; then
        log_info "Branch '${branch}' has ${ahead} commit(s) not in ${base}, but their changes are (squash or rebase merge)."
        ahead=0
    fi
    if [ "$ahead" -gt 0 ]; then
        sha="$(git -C "$repo" rev-parse --verify --quiet "refs/heads/${branch}" 2>/dev/null || true)"
        if [ -n "$sha" ]; then
            archive_branch "$repo" "$branch" "$sha" || true
        fi
        log_warn "Preserving stale worktree '${path}' — branch '${branch}' has ${ahead} unmerged commit(s) (archived, not destroyed)."
        return 0
    fi

    log_info "Pruning stale orphan worktree '${path}' (branch '${branch}', age ${age}s, no unmerged commits)."
    remove_worktree_and_branch "$repo" "$path" "$branch"
}

# branch_worktree_path <repo_path> <branch> — print the first worktree that
# has <branch> checked out and return 0, or print nothing and return 1. The
# listing is captured whole before the match, so no early-exit reader can cut
# git off under pipefail; return 2 when git cannot list the worktrees (#3843).
branch_worktree_path() {
    local repo="$1" branch="$2" listing
    listing="$(git -C "$repo" worktree list --porcelain 2>/dev/null)" || return 2
    awk -v b="refs/heads/${branch}" '
        $1=="worktree" { wt=substr($0, 10) }
        $1=="branch" && $2==b && !found { first=wt; found=1 }
        END { if (found) print first; exit !found }
    ' <<<"$listing"
}

# cleanup_on_failure <repo_path> <branch> — archive then tear down this run's
# worktree+branch. Returns 0 (best-effort), but never destroys unique commits
# without archiving them first. Returns 2, having archived and removed
# nothing, when git cannot list the worktrees (#3843).
cleanup_on_failure() {
    local repo="${1:-}" branch="${2:-}"
    if [ -z "$repo" ] || [ ! -d "$repo" ]; then
        log_warn "cleanup_on_failure: repo_path '${repo}' is not a directory; nothing to do."
        return 0
    fi
    if ! git -C "$repo" rev-parse --is-inside-work-tree >/dev/null 2>&1; then
        log_warn "cleanup_on_failure: '${repo}' is not a git work tree; nothing to do."
        return 0
    fi
    if [ -z "$branch" ] || ! valid_branch_name "$branch"; then
        log_warn "cleanup_on_failure: invalid or empty branch '${branch}'; refusing to act."
        return 0
    fi

    git -C "$repo" worktree prune >/dev/null 2>&1 || true

    # Locate the worktree registered for this branch (porcelain), with a
    # conventional fallback to <repo>/worktrees/<branch>.
    local path rc=0
    path="$(branch_worktree_path "$repo" "$branch")" || rc=$?
    if [ "$rc" -eq 2 ]; then
        log_warn "cleanup_on_failure: cannot list the worktrees of '${repo}'; nothing is removed."
        return 2
    fi
    if [ -z "$path" ] && [ -d "${repo}/worktrees/${branch}" ]; then
        path="${repo}/worktrees/${branch}"
    fi

    # Archive any commits this branch carries before destroying anything. If the
    # branch is not even present there is nothing to archive or remove.
    local sha
    sha="$(git -C "$repo" rev-parse --verify --quiet "refs/heads/${branch}" 2>/dev/null || true)"
    if [ -z "$sha" ]; then
        log_info "cleanup_on_failure: branch '${branch}' not present; pruning any stale worktree dir."
        if [ -n "$path" ] && within_worktrees_dir "$repo" "$path" && ! has_uncommitted_work "$path"; then
            git -C "$repo" worktree remove --force -- "$path" >/dev/null 2>&1 || rm -rf -- "$path" 2>/dev/null || true
            command -v amplihack >/dev/null 2>&1 && amplihack cleanup --apply --worktree-target "$path" >/dev/null || true
            git -C "$repo" worktree prune >/dev/null 2>&1 || true
        fi
        return 0
    fi

    local base ahead
    base="$(resolve_base_ref "$repo" || true)"
    ahead=1
    if [ -n "$base" ]; then
        ahead="$(commits_ahead "$repo" "$base" "$branch")"
        if [ "$ahead" -gt 0 ] && content_merged "$repo" "$base" "$branch"; then
            log_info "cleanup_on_failure: the changes on '${branch}' are already in ${base} (squash or rebase merge)."
            ahead=0
        fi
    fi

    if [ "$ahead" -gt 0 ]; then
        if ! archive_branch "$repo" "$branch" "$sha"; then
            log_warn "cleanup_on_failure: could not archive unique work on '${branch}'; refusing to prune (data-loss guard)."
            return 0
        fi
    else
        log_info "cleanup_on_failure: branch '${branch}' has no unmerged commits; pruning."
    fi

    if [ -n "$path" ] && ! within_worktrees_dir "$repo" "$path"; then
        log_warn "cleanup_on_failure: worktree '${path}' is outside managed worktrees/; pruning branch only."
        path=""
    fi
    if [ -n "$path" ] && [ -d "$path" ] && has_uncommitted_work "$path"; then
        log_warn "cleanup_on_failure: keeping '${path}' and branch '${branch}': the worktree has uncommitted or untracked changes (#1560)."
        return 0
    fi
    remove_worktree_and_branch "$repo" "$path" "$branch"
    return 0
}

# sweep_locked <repo_path> — run sweep under a non-blocking lock on
# <common git dir>/amplihack-worktree-sweep.lock (#2061). When another sweep of
# the same repository holds the lock, log the skip and return 0 before any
# prune, exclude edit, archive or removal. When the lock cannot be used (no
# flock, unresolvable common dir, symlinked lock path, unopenable file) warn
# and run unlocked, as before #2061. No wait, timeout or retry. Always returns 0.
sweep_locked() {
    local repo="${1:-}" common lock fd reason=""
    # Invalid input: let sweep log its own message; there is nothing to lock.
    if [ -z "$repo" ] || [ ! -d "$repo" ] \
        || ! git -C "$repo" rev-parse --is-inside-work-tree >/dev/null 2>&1; then
        sweep "$repo"
        return 0
    fi
    if ! command -v flock >/dev/null 2>&1; then
        reason="flock not found"
    elif ! common="$(common_git_dir "$repo")"; then
        reason="could not resolve the common git dir of '${repo}'"
    else
        lock="${common}/amplihack-worktree-sweep.lock"
        if [ -L "$lock" ]; then
            reason="lock path ${lock} is a symlink"
        # Append mode never truncates an existing file.
        elif ! { exec {fd}>>"$lock"; } 2>/dev/null; then
            reason="cannot open lock ${lock}"
        else
            # Exit 75 means another process holds the lock; any other failure
            # (for example ENOLCK on a filesystem without flock support) means
            # the lock cannot be used, which falls back to running unlocked.
            local rc=0
            flock -n -E 75 "$fd" 2>/dev/null || rc=$?
            if [ "$rc" -eq 75 ]; then
                exec {fd}>&-
                log_info "sweep skipped: lock held: ${lock}"
                return 0
            elif [ "$rc" -ne 0 ]; then
                exec {fd}>&-
                reason="cannot lock ${lock} (flock exit ${rc})"
            fi
        fi
    fi
    [ -n "$reason" ] && log_warn "${reason}; running sweep without a lock."
    sweep "$repo"
    # fd is open only when no fallback applied.
    [ -z "$reason" ] && exec {fd}>&-
    return 0
}

main() {
    local mode="${1:-}"
    case "$mode" in
        sweep)
            shift || true
            sweep_locked "${1:-}"
            ;;
        cleanup_on_failure)
            shift || true
            cleanup_on_failure "${1:-}" "${2:-}"
            ;;
        ""|-h|--help|help)
            cat >&2 <<'USAGE'
Usage:
  workflow_worktree_sweep.sh sweep <repo_path>
  workflow_worktree_sweep.sh cleanup_on_failure <repo_path> <branch>

Env:
  AMPLIHACK_WORKTREE_STALE_SECS   staleness threshold (default 86400)
  AMPLIHACK_WORKTREE_BASE_REF     base ref for the unmerged-diff gate

Archive refs (refs/amplihack-archive/<branch>) are local only; no remote is
contacted. The sweep subcommand holds a per-repository lock on
<common git dir>/amplihack-worktree-sweep.lock and skips when it is held.
USAGE
            [ -n "$mode" ] && return 0 || return 2
            ;;
        *)
            log_warn "unknown mode '${mode}'."
            return 2
            ;;
    esac
}

# Only run main when executed directly, so the file is safe to `source`.
if [ "${BASH_SOURCE[0]}" = "${0}" ]; then
    main "$@"
fi
