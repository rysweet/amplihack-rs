#!/usr/bin/env bash
# Run a cargo command from inside a git hook (issues #1278, #1381, #1440, #1771).
#
# Three kinds of ambient global state silently override what the caller meant.
# This script removes all three, in an order that matters -- see below. The
# fourth section covers caches that are symbolic links (issue #1771).
#
# 1. git's repository selection (issue #1278)
#
# git exports the repository it is working on into every hook it runs: GIT_DIR,
# and depending on the hook GIT_INDEX_FILE, GIT_PREFIX, GIT_WORK_TREE and
# friends. cargo inherits them, every test binary inherits them, and every git
# subprocess those binaries spawn inherits them too. Those variables outrank the
# working directory when git picks a repository, so a test that builds a temp
# repo and shells out to git silently operates on amplihack's own repository
# instead -- and the pre-push `cargo test` gate becomes unpassable, which is
# what trains people into `--no-verify`.
#
# Removing them restores the plain, correct meaning of "the repository is the
# one you pointed at". Identity variables (GIT_AUTHOR_*, GIT_COMMITTER_*) are
# deliberately left alone: they select an author, not a repository.
#
# This list is the shell twin of amplihack_git::REPOSITORY_ENV_VARS.
# tests/issue_1278_git_env_isolation.sh reads that constant out of the Rust
# source and checks this script scrubs every entry, so adding a variable to one
# side without the other fails CI.
#
# 2. the build cache (issue #1381)
#
# The hooks used to share one hardcoded CARGO_TARGET_DIR across every worktree,
# clone and parallel agent on the host. cargo then reused another branch's
# compiled metadata against your source, producing failures that belong to
# somebody else's code -- an E0061 for a function signature that does not exist
# on your branch, or E0460 "possibly newer version of crate" on doctests.
#
# The path below is therefore derived from the checkout root and MUST STAY
# checkout-specific. Shortening it back to a constant is the obvious
# "simplification" and it reintroduces the bug; two checkouts sharing a cache is
# the whole defect. A given checkout still reuses its own cache across runs,
# which is the reason to set the variable at all.
#
# Issue #2039: the name is the checkout hash only, with no run suffix, so
# every recipe run that commits in a checkout reuses that checkout's target
# instead of building a new one each run. Inside a run the target is recorded
# in the run's owned-paths as `created` or `reused` with the checkout path.
# Issue #3871: the run removes each target it recorded as `created` when it
# ends, also when its worktree is kept and when the checkout is a main
# checkout, unless another active run records it or a live process uses it.
# `amplihack cleanup` removes a target when the run's worktree is removed or
# the checkout is gone. Never by age, and never from this script.
#
# 3. the disk those caches live on (issue #1440)
#
# Per-checkout caches are 6-16 GB each and nothing ever removed them, so they
# accumulated on /tmp -- observed three times in one session at 12 dirs/122 GB,
# 5/57 GB and 7/62 GB, with /tmp at 98-99% full. cargo then died with
#
#     error: failed to write ... dep-graph.part.bin: No space left on device
#     error: could not compile `amplihack-hive` (lib) due to 1 previous error
#
# which reads as a compiler problem and is a full disk. Two agents diagnosed it
# from scratch in one night. Three things follow, and each is load-bearing:
#
#   a. The default cache lives under ${XDG_CACHE_HOME:-$HOME/.cache}, not under
#      /tmp. /home had 300+ GB free every single time /tmp was full, and
#      ~/.cache is the conventional home for a rebuildable cache. On hosts with
#      no writable HOME (some containers) we fall back to TMPDIR rather than
#      failing the hook.
#   b. Stale sibling caches are reclaimed -- see git-hook-cache-reclaim.sh.
#   c. A failing build reports the free space on the cache's filesystem, so
#      "no space left" can never again present itself as "could not compile".
#
# 4. symlinked caches and cache tagging (issue #1771)
#
# Hosts that keep build output on a separate volume replace each cache
# directory with a symbolic link into that volume. The rules for following,
# reclaiming and tagging such caches are in the reference page,
# docs/reference/pre-commit-build-cache.md, and the code that applies them is
# scripts/git-hook-cache-reclaim.sh.

set -euo pipefail

# The repository-selecting GIT_* names live in one shell file shared with
# auto-drive (#2033). It is found from this script's own path, never by asking
# git, because GIT_DIR may still be set here.
_git_repo_env="$(unset CDPATH; cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)/amplifier-bundle/tools/git-repo-env.sh"
if [ ! -f "$_git_repo_env" ] || [ -L "$_git_repo_env" ]; then
    echo "ERROR: git-repo-env.sh missing or a symlink at $_git_repo_env; refusing to run tests with inherited GIT_* (#2033)" >&2
    exit 1
fi
# shellcheck source-path=SCRIPTDIR/..
# shellcheck source=amplifier-bundle/tools/git-repo-env.sh
. "$_git_repo_env"
amplihack_clear_git_repo_env
unset _git_repo_env

# Reclaim caches whose directory has not been touched in this many days. cargo
# writes into the target dir throughout a build, so an untouched-for-days
# directory belongs to a checkout nobody is building any more. 0 disables the
# sweep.
CACHE_TTL_DAYS="${AMPLIHACK_PRECOMMIT_CACHE_TTL_DAYS:-7}"
# Anything other than a plain decimal integer (-1, 3.5, week) disables the sweep
# like 0 does, with one warning so that a typo does not silently bring back the
# #1771 leak. Leading zeros are dropped so that shell arithmetic cannot read
# 08 as octal, and more than nine digits is treated as "never stale".
case "$CACHE_TTL_DAYS" in
    '' | *[!0-9]*)
        printf 'amplihack: ignoring invalid AMPLIHACK_PRECOMMIT_CACHE_TTL_DAYS=%q; cache sweep disabled\n' \
            "$CACHE_TTL_DAYS" >&2
        CACHE_TTL_DAYS=0
        ;;
    *)
        if [ "${#CACHE_TTL_DAYS}" -gt 9 ]; then
            CACHE_TTL_DAYS=0
        else
            CACHE_TTL_DAYS=$((10#$CACHE_TTL_DAYS))
        fi
        ;;
esac
# Below this much free space on the cache's filesystem, a build failure is
# reported as a disk problem rather than a code problem.
CACHE_MIN_FREE_GIB="${AMPLIHACK_PRECOMMIT_CACHE_MIN_FREE_GIB:-5}"
CACHE_PREFIX="amplihack-precommit-target-"

# Order matters: the checkout root is resolved only AFTER the scrub above.
# Asking git which repository we are in while GIT_DIR is still set would answer
# with the hook's repository rather than this checkout -- the very confusion
# this script exists to remove -- and every worktree driven by the same hook
# would collide on one cache again.
checkout_toplevel() {
    git rev-parse --show-toplevel 2>/dev/null
}

checkout_hash() {
    local root="$1" digest
    # sha256sum is coreutils; shasum ships with macOS.
    if command -v sha256sum >/dev/null 2>&1; then
        digest="$(printf '%s' "$root" | sha256sum)"
    else
        digest="$(printf '%s' "$root" | shasum -a 256)"
    fi
    printf '%s' "${digest:0:12}"
}

# Where the per-checkout caches live. A rebuildable multi-gigabyte cache belongs
# in ~/.cache, not on /tmp: /tmp is small, shared by every process on the host,
# and filling it breaks everyone. TMPDIR remains the fallback for a host with no
# usable HOME -- a hook that refuses to run is worse than one on the old path.
#
# Issue #1808: inside or outside a recipe run, a validated absolute
# AMPLIHACK_WORK_ROOT puts the caches under <work root>/targets instead, so a
# run's build output lives with the rest of its files and `amplihack cleanup`
# can find it. Any other value keeps the XDG path below.
#
# Issue #3871: AMPLIHACK_BUILD_TARGET_ROOT, when set, names the folder the
# build folders go in directly, ahead of the work root and the XDG path, so a
# host can keep them on another disk without moving the whole work root. It
# must pass work_root_usable, and the hook never creates it. An unusable value
# prints one line on stderr (stdout carries the path) and the order below
# applies unchanged. An empty value is the same as unset.

# owner_and_mode <path> — "<uid> <octal mode>" (GNU stat, then BSD stat).
owner_and_mode() {
    stat -c '%u %a' -- "$1" 2>/dev/null || stat -f '%u %Lp' -- "$1" 2>/dev/null
}

# work_root_usable <dir> — the work root already exists as a real folder (not
# a symlink) owned by this user, is not group- or world-writable, and is
# neither / nor $HOME. The hook never creates the work root itself.
work_root_usable() {
    local dir="$1" real home_real stat_out uid mode
    case "$dir" in
        /*) ;;
        *) return 1 ;;
    esac
    [ -d "$dir" ] && [ ! -L "$dir" ] || return 1
    real="$(cd -P -- "$dir" 2>/dev/null && pwd -P)" || return 1
    [ "$real" != "/" ] || return 1
    if [ -n "${HOME:-}" ] && home_real="$(cd -P -- "$HOME" 2>/dev/null && pwd -P)"; then
        [ "$real" != "$home_real" ] || return 1
    fi
    stat_out="$(owner_and_mode "$dir")" || return 1
    uid="${stat_out%% *}"
    mode="${stat_out##* }"
    [ "$uid" = "$(id -u)" ] || return 1
    case "$mode" in
        *[!0-7]*|"") return 1 ;;
    esac
    [ $((8#$mode & 8#022)) -eq 0 ]
}

cache_root() {
    local base work="${AMPLIHACK_WORK_ROOT:-}" builds="${AMPLIHACK_BUILD_TARGET_ROOT:-}"
    if [ -n "$builds" ]; then
        if work_root_usable "$builds"; then
            printf '%s' "$builds"
            return 0
        fi
        printf 'amplihack: AMPLIHACK_BUILD_TARGET_ROOT %q is not used: it must be an existing folder that is not a link, is owned by this user, is not writable by group or others, and is neither the filesystem root nor the home folder; using the usual build folder location\n' \
            "$builds" >&2
    fi
    if [ -n "$work" ] && work_root_usable "$work" \
        && (umask 077 && mkdir -p "$work/targets") 2>/dev/null \
        && [ -d "$work/targets" ] && [ ! -L "$work/targets" ]; then
        printf '%s' "$work/targets"
        return 0
    fi
    base="${XDG_CACHE_HOME:-${HOME:+$HOME/.cache}}"
    if [ -n "$base" ] && mkdir -p "$base/amplihack" 2>/dev/null; then
        printf '%s' "$base/amplihack"
        return 0
    fi
    printf '%s' "${TMPDIR:-/tmp}"
}

# Issue #1808: a run id cleanup would also accept, `^[0-9a-f-]{1,64}$`.
valid_run_id() {
    local id="${AMPLIHACK_RUN_ID:-}"
    [ -n "$id" ] || return 1
    [ "${#id}" -le 64 ] || return 1
    case "$id" in
        *[!0-9a-f-]*) return 1 ;;
    esac
    return 0
}

# Issue #2039: inside a run, record the target in the run's owned-paths as
#   target<TAB><dir><TAB><TAB><origin><TAB><checkout>
# where <origin> is `created` or `reused` (decided before cargo runs) and
# <checkout> is the toplevel the target belongs to. The run removes a
# `created` target when it ends (issue #3871), also when its worktree is kept
# and when the checkout is a main checkout. Cleanup removes a target on an
# event (the run's worktree removed, the checkout gone, or an explicit
# worktree teardown). Never by age.
#
# Only a run folder named after the validated run id is written to, and a
# symlinked file is refused. Nothing is written when the checkout is unknown
# or a path holds a tab, CR or newline (the line could not be read back), or
# when a line for this target already exists. Every value goes through
# printf '%s', so a path is data and never a format or an option.
record_owned_target() {
    local dir="$1" origin="$2" checkout="$3" run_dir="${AMPLIHACK_RUN_DIR:-}" owned prefix line
    local bad=$'*[\t\r\n]*'
    valid_run_id || return 0
    [ -n "$checkout" ] || return 0
    case "$run_dir" in
        /*) ;;
        *) return 0 ;;
    esac
    case "$checkout" in
        /*) ;;
        *) return 0 ;;
    esac
    # shellcheck disable=SC2254
    case "$dir$checkout" in
        $bad) return 0 ;;
    esac
    case "$origin" in
        created | reused) ;;
        *) return 0 ;;
    esac
    [ "$(basename -- "$run_dir")" = "$AMPLIHACK_RUN_ID" ] || return 0
    [ -d "$run_dir" ] && [ ! -L "$run_dir" ] || return 0
    owned="$run_dir/owned-paths"
    [ -L "$owned" ] && return 0
    prefix="$(printf 'target\t%s\t' "$dir")"
    if [ -f "$owned" ]; then
        # An exact prefix match: the quoted pattern is literal, so a path
        # holding *, ? or [ matches only itself.
        while IFS= read -r line || [ -n "$line" ]; do
            case "$line" in
                "$prefix"*) return 0 ;;
            esac
        done < "$owned"
    fi
    (umask 077 && printf 'target\t%s\t\t%s\t%s\n' "$dir" "$origin" "$checkout" >> "$owned") 2>/dev/null \
        || printf 'amplihack: warning: could not record cache ownership for %s\n' "$dir" >&2
}

# `df` on the nearest existing ancestor: the cache directory itself may not
# exist yet, and asking about a missing path answers nothing.
report_cache_space() {
    local dir="$1" probe="$1" avail mount
    while [ -n "$probe" ] && [ "$probe" != "/" ] && [ ! -d "$probe" ]; do
        probe="$(dirname "$probe")"
    done
    avail=""
    mount=""
    read -r avail mount < <(df -Pk "$probe" 2>/dev/null | awk 'NR==2 {print $4, $6}') || true
    [ -n "$avail" ] || return 0

    local avail_gib
    avail_gib="$(awk -v k="$avail" 'BEGIN { printf "%.1f", k / 1048576 }')"

    if awk -v k="$avail" -v min="$CACHE_MIN_FREE_GIB" \
        'BEGIN { exit !(k / 1048576 < min) }'; then
        {
            echo
            echo "==============================================================="
            echo "amplihack: OUT OF DISK SPACE -- this is not a compile error."
            echo
            printf '  build cache : %s\n' "$dir"
            printf '  filesystem  : %s -- %s GiB free (want %s GiB)\n' \
                "$mount" "$avail_gib" "$CACHE_MIN_FREE_GIB"
            echo
            echo "  cargo reports a full disk as 'No space left on device"
            echo "  (os error 28)' and then 'could not compile <crate>'."
            echo "  Read that as storage, not as code (issue #1440)."
            echo
            if [ "$CACHE_OWNED" -eq 1 ]; then
                echo "  These caches are rebuildable. With no build running:"
                printf '    rm -rf %s/%s*\n' "$(dirname "$dir")" "$CACHE_PREFIX"
            fi
            echo "==============================================================="
            echo
        } >&2
    else
        printf 'amplihack: build cache %s -- %s GiB free on %s.\n' \
            "$dir" "$avail_gib" "$mount" >&2
    fi
}

# An explicitly provided CARGO_TARGET_DIR still wins: this is a default, not an
# override. Ambient state overriding explicit intent is the bug, not the fix.
# Reclaim only ever runs over caches this script owns, so an explicit directory
# is never swept.
if [ -n "${CARGO_TARGET_DIR:-}" ]; then
    export CARGO_TARGET_DIR
    CACHE_OWNED=0
else
    CACHE_OWNED=1
    MY_UID="$(id -u)"
    # shellcheck source-path=SCRIPTDIR
    # shellcheck source=git-hook-cache-reclaim.sh
    . "$(dirname -- "${BASH_SOURCE[0]}")/git-hook-cache-reclaim.sh"
    _cache_root="$(cache_root)"
    # Issue #2039: one target per checkout. The name is the checkout hash
    # only, inside or outside a run, so every run that commits in a checkout
    # reuses its build. The toplevel is read once: it is both the hash input
    # and the checkout recorded for cleanup. When git cannot name it, $PWD is
    # hashed and nothing is recorded.
    _checkout="$(checkout_toplevel)" || _checkout=""
    _cache_dir="$_cache_root/$CACHE_PREFIX$(checkout_hash "${_checkout:-$PWD}")"
    # Issue #1851: under the TMPDIR fallback the name can be predicted, so
    # another user can make it first. mkdir claims a free name in one step. A
    # name somebody else holds is replaced by a private folder: one an earlier
    # call made, else a new one. None of this may stop the command.
    _claimed=0
    _cache_dir_ours=1
    if [ "$_cache_root" = "${TMPDIR:-/tmp}" ]; then
        if (umask 077 && mkdir -- "$_cache_dir") 2>/dev/null; then
            _claimed=1
        elif { [ -e "$_cache_dir" ] || [ -L "$_cache_dir" ]; } \
            && { ! owned_by_me "$_cache_dir" \
                || { [ -L "$_cache_dir" ] && _resolved="$(resolve_dir "$_cache_dir")" \
                    && [ -n "$_resolved" ] && ! owned_by_me "$_resolved"; }; }; then
            _private=""
            for _candidate in "$_cache_dir".*; do
                if [ -d "$_candidate" ] && [ ! -L "$_candidate" ] && owned_by_me "$_candidate"; then
                    _private="$_candidate"
                    break
                fi
            done
            if [ -z "$_private" ] && _private="$(mktemp -d "$_cache_dir.XXXXXX" 2>/dev/null)"; then
                _claimed=1
            fi
            if [ -n "$_private" ]; then
                printf 'amplihack: warning: build cache %q belongs to another user; using %q\n' \
                    "$_cache_dir" "$_private" >&2
                _cache_dir="$_private"
            else
                _cache_dir_ours=0
                printf 'amplihack: warning: build cache %q belongs to another user and no private folder could be made; using it\n' \
                    "$_cache_dir" >&2
            fi
        fi
    fi
    export CARGO_TARGET_DIR="$_cache_dir"
    # Issue #1771, in this order: clear a dangling link at the current path so
    # cargo can create a real directory, reclaim stale siblings, then tag the
    # current cache. A link owned by somebody else is never touched.
    if [ -L "$_cache_dir" ]; then
        if ! owned_by_me "$_cache_dir"; then
            _cache_dir_ours=0
            printf 'amplihack: warning: build cache %q is a link owned by another user; leaving it alone\n' \
                "$_cache_dir" >&2
        elif [ ! -e "$_cache_dir" ]; then
            printf 'amplihack: removing dangling build cache link: %q\n' "$_cache_dir" >&2
            rm -f -- "$_cache_dir" 2>/dev/null \
                || printf 'amplihack: could not remove %q\n' "$_cache_dir" >&2
        fi
    fi
    # Issue #2039 (D3): created or reused is decided before cargo runs, after
    # a dangling link was cleared (so it counts as created) and before the
    # reclaim or the tag can change what is there.
    if [ "$_claimed" -eq 0 ] && { [ -e "$_cache_dir" ] || [ -L "$_cache_dir" ]; }; then
        _origin=reused
    else
        _origin=created
    fi
    reclaim_stale_caches "$_cache_root" "$_cache_dir"
    if [ "$_cache_dir_ours" -eq 1 ]; then
        write_cachedir_tag "$_cache_dir"
        record_owned_target "$_cache_dir" "$_origin" "$_checkout"
    fi
fi

# 5. lbug's C++ library (scripts/lbug-prebuilt.sh)
#
# Each checkout has its own target directory (section 2), so the lbug crate's
# build script would compile its ~2,000 C++ files again in every checkout. Use
# the host's shared prebuilt copy for this checkout's lbug version when it is
# already built (`ready` never starts a build: a hook must not start a long C++
# build, and tests run this script under throwaway homes). Otherwise lbug
# builds the normal way. Build the copy once with scripts/lbug-prebuilt.sh.
# Only Cargo commands need these build variables. Cache probes (printenv,
# true, etc.) must not invoke rustc: rustup can install a toolchain when the
# probe deliberately supplies a private HOME without an installed toolchain.
if [[ "${1:-}" == cargo || "${1:-}" == */cargo ]] \
    && [ -z "${LBUG_LIBRARY_DIR:-}" ] \
    && [ -x "$(dirname "${BASH_SOURCE[0]}")/lbug-prebuilt.sh" ]; then
    while IFS='=' read -r _lbug_key _lbug_value; do
        case "$_lbug_key" in
            LBUG_LIBRARY_DIR|LBUG_INCLUDE_DIR) export "$_lbug_key=$_lbug_value" ;;
        esac
    done < <("$(dirname "${BASH_SOURCE[0]}")/lbug-prebuilt.sh" ready 2>/dev/null || true)
    if [ -z "${LBUG_LIBRARY_DIR:-}" ] || [ -z "${LBUG_INCLUDE_DIR:-}" ]; then
        unset LBUG_LIBRARY_DIR LBUG_INCLUDE_DIR
    fi
fi

# Deliberately not `exec`: the whole point of (3c) is to look at the disk after
# a failure, which a process that replaced itself cannot do.
set +e
"$@"
status=$?
set -e

if [ "$status" -ne 0 ]; then
    report_cache_space "$CARGO_TARGET_DIR"
fi

exit "$status"
