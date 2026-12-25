# shellcheck shell=bash
# The cleanup half of git-hook-cargo.sh, which sources it: reclaiming stale
# build caches and tagging the current one (issues #1440, #1771, #1851). The
# rules are in docs/reference/pre-commit-build-cache.md.
#
# The caller sets CACHE_TTL_DAYS, CACHE_PREFIX and MY_UID.

# Is a build writing into this cache right now?
#
# NOT `fuser -m "$dir"`. That reports on the whole FILESYSTEM the directory sits
# on, not the directory, so on a shared mount it calls every cache busy and
# tells you nothing. It cost a round of misdiagnosis.
#
# cargo takes an exclusive flock on .cargo-lock for the duration of a build, so
# asking for that same lock is exact and costs nothing. The lock lives in the
# profile directory (<target>/debug/.cargo-lock, <target>/release/.cargo-lock)
# as well as at the target root, so every one of those is probed (#1771). Where
# flock(1) is missing we fall back to `lsof +D`, which does look at this
# directory (it correctly reported open_fds=0 for the caches on /tmp). With
# neither tool we decline to delete: deleting a cache out from under a live
# build produces failures that look like code defects, which is far more
# expensive than a stale directory left on disk.
cache_in_use() {
    local dir="$1" lock
    if command -v flock >/dev/null 2>&1; then
        # Without nullglob an unmatched pattern stays literal; the -e test
        # skips it.
        for lock in "$dir/.cargo-lock" "$dir"/*/.cargo-lock; do
            [ -e "$lock" ] || continue
            flock --nonblock --exclusive "$lock" true 2>/dev/null || return 0
        done
        return 1
    fi
    if command -v lsof >/dev/null 2>&1; then
        [ -n "$(lsof -t +D "$dir" 2>/dev/null)" ] && return 0
        return 1
    fi
    return 0
}

# Print the physical path of an absolute directory, following links, or print
# nothing. CDPATH is cleared so an exported value cannot redirect the cd, and a
# relative path is refused outright.
resolve_dir() {
    case "$1" in
        /*) ;;
        *) return 0 ;;
    esac
    (CDPATH='' cd -P -- "$1" 2>/dev/null && pwd -P) || true
}

# Does this directory look like a cargo target dir? A bare debug/ or release/
# is not enough: plenty of non-cargo trees have one.
is_cargo_target() {
    local dir="$1" sig="" profile
    if [ -f "$dir/CACHEDIR.TAG" ] && [ ! -L "$dir/CACHEDIR.TAG" ]; then
        IFS= read -r sig < "$dir/CACHEDIR.TAG" 2>/dev/null || true
        [ "$sig" = "Signature: 8a477f597d28d172789f06886806bc55" ] && return 0
    fi
    [ -f "$dir/.rustc_info.json" ] && return 0
    for profile in debug release; do
        [ -d "$dir/$profile" ] || continue
        [ -d "$dir/$profile/.fingerprint" ] && return 0
        [ -e "$dir/$profile/.cargo-lock" ] && return 0
    done
    return 1
}

# Stale means nothing within two levels of the directory was modified in the
# last CACHE_TTL_DAYS days. cargo rewrites debug/deps and debug/.fingerprint on
# every build but may leave the target root alone, so the root's own mtime is
# not enough. `-mtime -N` is the complement of the `-mtime +TTL` test #1440
# used. Callers must have checked CACHE_TTL_DAYS is a positive integer.
# If find cannot read a subdirectory, its errors are discarded and the cache can
# be classed as stale; deletion still requires ownership, a Cargo-shaped target
# and a free lock.
is_stale() {
    [ -z "$(find "$1" -maxdepth 2 -mtime -$((CACHE_TTL_DAYS + 1)) -print -quit 2>/dev/null)" ]
}

# Has a link itself not been created or touched in the last CACHE_TTL_DAYS
# days? find does not follow links by default, so this reads the link's own
# mtime, which is all a dangling link has.
link_is_stale() {
    [ -z "$(find "$1" -maxdepth 0 -mtime -$((CACHE_TTL_DAYS + 1)) -print -quit 2>/dev/null)" ]
}

# Is this path, measured without following a link, owned by the current user?
# find does not follow links by default, so for a link this is the link's own
# owner. CI runs as one user, so a foreign-owned fixture cannot be built there;
# the test documents this rather than exercising it. MY_UID is set once in the
# main block; it is called for every entry, and `id -u` is a fork each time.
owned_by_me() {
    [ -n "$(find "$1" -maxdepth 0 -user "$MY_UID" 2>/dev/null)" ]
}

# Write cargo's CACHEDIR.TAG into an existing directory that has none. cargo
# writes the tag only into a target dir it creates, and this script's caches
# often exist before cargo runs (made by an earlier build, or turned into a link
# by a host wrapper), so issue #1771 requires the script to write it. Nothing
# is written when CACHEDIR.TAG exists or is a link, dangling or not, and the
# write itself runs under noclobber so it can neither follow a link created in
# the meantime nor replace a file. A failed write (read-only directory, full
# disk) is reported and otherwise ignored: a missing tag must not fail a hook.
write_cachedir_tag() {
    local dir="$1"
    [ -d "$dir" ] || return 0
    if [ -e "$dir/CACHEDIR.TAG" ] || [ -L "$dir/CACHEDIR.TAG" ]; then
        return 0
    fi
    (
        set -C
        printf '%s\n' \
            'Signature: 8a477f597d28d172789f06886806bc55' \
            '# This file is a cache directory tag created by cargo.' \
            '# For information about cache directory tags see https://bford.info/cachedir/' \
            > "$dir/CACHEDIR.TAG"
    ) 2>/dev/null || printf 'amplihack: could not write CACHEDIR.TAG in %q; continuing\n' \
        "$dir" >&2 || true
}

# Must this resolved path never be deleted?
#   is_protected_path <path> <current-cache> <guard>...
# True for an empty path, /, a path inside the current cache, and a path equal
# to or an ancestor of the current cache or any guard (cache root, HOME,
# checkout). Empty guards are ignored.
is_protected_path() {
    local path="$1" current="$2" guard
    shift
    case "$path" in
        '' | /) return 0 ;;
    esac
    if [ -n "$current" ]; then
        case "$path/" in
            "$current"/?*) return 0 ;;
        esac
    fi
    for guard in "$@"; do
        [ -n "$guard" ] || continue
        [ "$path" = "$guard" ] && return 0
        case "$guard/" in
            "$path"/*) return 0 ;;
        esac
    done
    return 1
}

# Age-based (LRU) reclaim. CACHE_PREFIX* matches both the hash-only name and
# the older `-run-<run id>` name (issues #1808, #2039), and owned_by_me below keeps it to the
# user's own entries. Every worktree gets its own hash, so parallel agents
# multiply these fast; without this the only thing that ever frees the space is
# a human noticing a full disk.
#
# Entries are directories or links (#1771). A link is reclaimed by deleting its
# target and then the link, but only when the target looks like a cargo target
# dir; see "Reclaim rules" in docs/reference/pre-commit-build-cache.md.
reclaim_stale_caches() {
    local root="$1" keep="$2" entry resolved
    local real_root real_home="" real_keep="" real_top="" top
    [ "$CACHE_TTL_DAYS" -gt 0 ] || return 0
    root="${root%/}"
    case "$root" in
        /?*) ;;
        *) return 0 ;;
    esac
    [ -d "$root" ] || return 0
    real_root="$(resolve_dir "$root")"
    [ -n "$real_root" ] || return 0
    if [ -n "${HOME:-}" ]; then
        real_home="$(resolve_dir "$HOME")"
    fi
    if [ -d "$keep" ]; then
        real_keep="$(resolve_dir "$keep")"
    else
        real_keep="$(resolve_dir "$(dirname "$keep")")"
        [ -n "$real_keep" ] && real_keep="$real_keep/$(basename "$keep")"
    fi
    top="$(git rev-parse --show-toplevel 2>/dev/null)" || top=""
    [ -n "$top" ] && real_top="$(resolve_dir "$top")"

    # find lists only directories and links, and every path starts with the
    # absolute root checked above. The case below repeats what find already
    # guarantees; it is kept as the S1 guard in front of rm -rf.
    while IFS= read -r -d '' entry; do
        case "$entry" in
            "$root"/?*) ;;
            *) continue ;;
        esac
        [ "$entry" = "$keep" ] && continue
        owned_by_me "$entry" || continue
        if [ -L "$entry" ]; then
            if [ ! -e "$entry" ]; then
                # The target may be on a volume that is only unmounted for now.
                # Removing the link at once would orphan the target when the
                # volume returns, so wait until the link itself is past the TTL.
                link_is_stale "$entry" || continue
                printf 'amplihack: removing dangling build cache link: %q\n' "$entry" >&2
                rm -f -- "$entry" 2>/dev/null \
                    || printf 'amplihack: could not remove %q\n' "$entry" >&2
                continue
            fi
            # A link to a regular file is not a cache; leave it alone.
            [ -d "$entry" ] || continue
        fi

        resolved="$(resolve_dir "$entry")"
        is_protected_path "$resolved" "$real_keep" "$real_root" "$real_home" "$real_top" \
            && continue
        owned_by_me "$resolved" || continue
        is_stale "$resolved" || continue
        cache_in_use "$resolved" && continue

        if [ -L "$entry" ]; then
            if ! is_cargo_target "$resolved"; then
                printf 'amplihack: kept %q: target %q does not look like a Cargo target dir\n' \
                    "$entry" "$resolved" >&2
                continue
            fi
            printf 'amplihack: reclaiming build cache untouched for %s+ days: %q -> %q\n' \
                "$CACHE_TTL_DAYS" "$entry" "$resolved" >&2
            if rm -rf -- "$resolved" 2>/dev/null; then
                rm -f -- "$entry" 2>/dev/null \
                    || printf 'amplihack: could not remove %q\n' "$entry" >&2
            else
                printf 'amplihack: could not fully remove %q; link %q kept\n' \
                    "$resolved" "$entry" >&2
            fi
        else
            printf 'amplihack: reclaiming build cache untouched for %s+ days: %q\n' \
                "$CACHE_TTL_DAYS" "$entry" >&2
            rm -rf -- "$entry" 2>/dev/null \
                || printf 'amplihack: could not fully remove %q\n' "$entry" >&2
        fi
    done < <(find "$root" -mindepth 1 -maxdepth 1 \( -type d -o -type l \) \
        -name "$CACHE_PREFIX*" -print0 2>/dev/null)
}
