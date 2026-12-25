#!/usr/bin/env bash
# Issue #1440: the pre-commit build caches must not fill /tmp, must be
# reclaimed, and a full disk must never present itself as a compile error.
#
# scripts/git-hook-cargo.sh gives every checkout its own multi-gigabyte
# CARGO_TARGET_DIR (#1381). Nothing ever removed them and they lived on /tmp,
# so they accumulated -- 12 dirs / 122 GB, then 5 / 57 GB, then 7 / 62 GB in
# one session, with /tmp at 98-99% full while /home had 300+ GB free. cargo
# then failed with
#
#     error: failed to write ... dep-graph.part.bin: No space left on device
#     error: could not compile `amplihack-hive` (lib) due to 1 previous error
#
# which names the compiler for what is a storage failure. Two agents diagnosed
# it independently from scratch.
#
# This test locks in the three halves of the fix:
#   1. the default cache lives under ~/.cache, never under /tmp,
#      and an explicit CARGO_TARGET_DIR still wins;
#   2. stale caches are reclaimed, and a cache a live build holds is NOT --
#      deleting one of those produces failures that look like code defects;
#   3. a failed build reports free space on the cache's filesystem, loudly
#      when the disk is the reason.
#
# Run: bash tests/issue_1440_precommit_cache_location.sh
# (also run under CI's shell: bash --noprofile --norc -e -o pipefail <this>)

set -uo pipefail

REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
WRAPPER="$REPO_ROOT/scripts/git-hook-cargo.sh"

pass=0
fail=0
TMPROOT="$(mktemp -d)"
trap 'rm -rf "$TMPROOT"' EXIT

# The bug under test in #1278 bites this test too: an inherited GIT_DIR makes
# `git init <path>` ignore its path argument, so scrub before building fixtures.
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_PREFIX GIT_COMMON_DIR \
    GIT_OBJECT_DIRECTORY GIT_ALTERNATE_OBJECT_DIRECTORIES GIT_QUARANTINE_PATH \
    GIT_NAMESPACE GIT_CEILING_DIRECTORIES GIT_DISCOVERY_ACROSS_FILESYSTEM \
    GIT_INDEX_VERSION 2>/dev/null || true

record_pass() {
    printf 'ok   %s\n' "$1"
    pass=$((pass + 1))
}

record_fail() {
    printf 'FAIL %s\n' "$1" >&2
    [ -n "${2:-}" ] && printf '     %s\n' "$2" >&2
    fail=$((fail + 1))
}

assert_eq() {
    if [ "$2" = "$3" ]; then
        record_pass "$1"
    else
        record_fail "$1" "expected <$2>, got <$3>"
    fi
}

assert_contains() {
    case "$3" in
        *"$2"*) record_pass "$1" ;;
        *) record_fail "$1" "output did not contain <$2>: ${3:0:400}" ;;
    esac
}

assert_absent() {
    case "$3" in
        *"$2"*) record_fail "$1" "output unexpectedly contained <$2>" ;;
        *) record_pass "$1" ;;
    esac
}

if [ -x "$WRAPPER" ]; then
    record_pass "scripts/git-hook-cargo.sh exists and is executable"
else
    record_fail "scripts/git-hook-cargo.sh exists and is executable" "$WRAPPER"
    echo "passed: $pass, failed: $fail"
    exit 1
fi

FAKE_HOME="$TMPROOT/home"
FAKE_CACHE="$FAKE_HOME/.cache"
CACHE_ROOT="$FAKE_CACHE/amplihack"
PREFIX="amplihack-precommit-target-"
mkdir -p "$FAKE_HOME"

# Fixture checkouts. Two of them, because the per-checkout cache from #1381 has
# to survive this change.
one="$TMPROOT/checkout-one"
two="$TMPROOT/checkout-two"
mkdir -p "$one" "$two"
git init --quiet "$one" >/dev/null 2>&1 || true
git init --quiet "$two" >/dev/null 2>&1 || true

# Ask the wrapper what target directory it would use. `env -u` so an ambient
# CARGO_TARGET_DIR cannot mask the default; TTL 0 so this probe never sweeps.
target_dir_for() {
    (
        cd "$1" || exit 1
        env -u CARGO_TARGET_DIR \
            HOME="$FAKE_HOME" XDG_CACHE_HOME="$FAKE_CACHE" TMPDIR=/tmp \
            AMPLIHACK_PRECOMMIT_CACHE_TTL_DAYS=0 \
            "$WRAPPER" printenv CARGO_TARGET_DIR
    ) 2>/dev/null
}

# ---------------------------------------------------------------------------
# 1. Location: ~/.cache, not /tmp.
# ---------------------------------------------------------------------------

dir_one="$(target_dir_for "$one")" || dir_one=""
dir_two="$(target_dir_for "$two")" || dir_two=""

if [ -n "$dir_one" ]; then
    record_pass "the wrapper still exports a default CARGO_TARGET_DIR"
else
    record_fail "the wrapper still exports a default CARGO_TARGET_DIR" "got nothing"
fi

# Ordered on purpose: a cache home that itself sits under the test's temp root
# is fine -- what must never happen is the cache landing on the temp filesystem
# *instead of* the cache home, which is the shape the bug had.
case "$dir_one" in
    "$CACHE_ROOT"/*)
        record_pass "the default build cache is not on the temp filesystem" ;;
    /tmp/*|/var/tmp/*|/var/folders/*|"${TMPDIR:-/tmp}"/*)
        record_fail "the default build cache is not on the temp filesystem" \
            "resolved to <$dir_one>; /tmp is small and shared, and filling it breaks every user on the host (#1440)" ;;
    *)
        record_pass "the default build cache is not on the temp filesystem" ;;
esac

case "$dir_one" in
    "$CACHE_ROOT"/*) record_pass "the default build cache lives under XDG_CACHE_HOME/amplihack" ;;
    *) record_fail "the default build cache lives under XDG_CACHE_HOME/amplihack" \
        "expected a path under <$CACHE_ROOT>, got <$dir_one>" ;;
esac

# With XDG unset it must still land under $HOME/.cache, not /tmp.
home_default="$(
    cd "$one" || exit 1
    env -u CARGO_TARGET_DIR -u XDG_CACHE_HOME \
        HOME="$FAKE_HOME" TMPDIR=/tmp AMPLIHACK_PRECOMMIT_CACHE_TTL_DAYS=0 \
        "$WRAPPER" printenv CARGO_TARGET_DIR 2>/dev/null
)" || home_default=""
case "$home_default" in
    "$FAKE_HOME"/.cache/amplihack/*) record_pass "with no XDG_CACHE_HOME the cache falls back to \$HOME/.cache" ;;
    *) record_fail "with no XDG_CACHE_HOME the cache falls back to \$HOME/.cache" \
        "got <$home_default>" ;;
esac

# TMPDIR must not drag the cache back onto a temp filesystem.
tmpdir_default="$(
    cd "$one" || exit 1
    env -u CARGO_TARGET_DIR HOME="$FAKE_HOME" XDG_CACHE_HOME="$FAKE_CACHE" \
        TMPDIR="$TMPROOT/tmpdir" AMPLIHACK_PRECOMMIT_CACHE_TTL_DAYS=0 \
        "$WRAPPER" printenv CARGO_TARGET_DIR 2>/dev/null
)" || tmpdir_default=""
assert_eq "TMPDIR does not override the cache location" "$dir_one" "$tmpdir_default"

# ---------------------------------------------------------------------------
# 2. The #1381 contract still holds: per checkout, stable, explicit wins.
# ---------------------------------------------------------------------------

if [ -n "$dir_one" ] && [ "$dir_one" != "$dir_two" ]; then
    record_pass "separate checkouts still get separate build caches (#1381)"
else
    record_fail "separate checkouts still get separate build caches (#1381)" \
        "both resolved to <$dir_one>"
fi

assert_eq "the same checkout reuses its own cache" "$dir_one" "$(target_dir_for "$one")"

explicit="$(
    cd "$one" || exit 1
    CARGO_TARGET_DIR=/explicit/path HOME="$FAKE_HOME" XDG_CACHE_HOME="$FAKE_CACHE" \
        "$WRAPPER" printenv CARGO_TARGET_DIR 2>/dev/null
)" || explicit=""
assert_eq "an explicit CARGO_TARGET_DIR is still honoured" "/explicit/path" "$explicit"

# ---------------------------------------------------------------------------
# 3. Reclaim.
#
# Stale caches go; fresh ones, the current one, foreign directories and -- above
# all -- a cache a live build is holding stay. Deleting that last one produces
# failures that look like code defects and cost a round of misdiagnosis.
# ---------------------------------------------------------------------------

mkdir -p "$CACHE_ROOT"
stale="$CACHE_ROOT/${PREFIX}stale0000abcd"
fresh="$CACHE_ROOT/${PREFIX}fresh0000abcd"
locked="$CACHE_ROOT/${PREFIX}locked000abc"
foreign="$CACHE_ROOT/some-other-directory"
mkdir -p "$stale/debug" "$fresh/debug" "$locked/debug" "$foreign"
: > "$locked/.cargo-lock"
mkdir -p "$dir_one"
: > "$dir_one/.cargo-lock"

age_ok=1
# The wrapper measures age to depth 2 (#1771), so the stale cache's debug/ is
# aged as well; a debug/ written moments ago means a build ran moments ago.
# The locked cache's debug/ and .cargo-lock are aged too, so that it looks
# stale and only the lock keeps it. Contents are aged before their directory,
# because touching a file inside a directory does not reset the directory.
for d in "$stale/debug" "$stale" "$locked/debug" "$locked/.cargo-lock" "$locked" "$foreign" "$dir_one"; do
    touch -d '30 days ago' "$d" 2>/dev/null || age_ok=0
done

if [ "$age_ok" -eq 1 ]; then
    # A live build holds an exclusive flock on <target>/.cargo-lock for the whole
    # build. Hold it here on our own fd: the sweep runs in a child process whose
    # own flock(1) opens the file fresh, so it sees genuine contention. No
    # sleeps, no races. Append mode does not truncate the file, so its mtime
    # stays aged.
    holding=0
    if command -v flock >/dev/null 2>&1; then
        exec 9>>"$locked/.cargo-lock"
        if flock --nonblock --exclusive 9; then
            holding=1
        fi
    fi

    sweep_out="$(
        cd "$one" || exit 1
        env -u CARGO_TARGET_DIR HOME="$FAKE_HOME" XDG_CACHE_HOME="$FAKE_CACHE" \
            AMPLIHACK_PRECOMMIT_CACHE_TTL_DAYS=7 \
            "$WRAPPER" true 2>&1
    )" || true

    if [ -d "$stale" ]; then
        record_fail "a cache untouched for 30 days is reclaimed" \
            "$stale still exists; nothing ever frees this space (#1440). sweep said: ${sweep_out:0:300}"
    else
        record_pass "a cache untouched for 30 days is reclaimed"
    fi

    if [ -d "$fresh" ]; then
        record_pass "a recently used cache is kept"
    else
        record_fail "a recently used cache is kept" "$fresh was deleted"
    fi

    if [ -d "$dir_one" ]; then
        record_pass "the cache this run is about to use is never swept"
    else
        record_fail "the cache this run is about to use is never swept" "$dir_one was deleted"
    fi

    if [ -d "$foreign" ]; then
        record_pass "directories outside the ${PREFIX}* namespace are left alone"
    else
        record_fail "directories outside the ${PREFIX}* namespace are left alone" \
            "$foreign was deleted"
    fi

    if [ "$holding" -eq 1 ]; then
        if [ -d "$locked" ]; then
            record_pass "a stale cache a live build holds is NOT deleted"
        else
            record_fail "a stale cache a live build holds is NOT deleted" \
                "$locked was deleted out from under a running build"
        fi
        exec 9>&-
    else
        printf 'skip flock(1) unavailable: live-build protection unverified\n'
    fi

    # An explicit CARGO_TARGET_DIR means the caller owns the storage; the
    # wrapper must not go sweeping directories it did not create.
    survivor="$CACHE_ROOT/${PREFIX}survivor0000"
    mkdir -p "$survivor"
    touch -d '30 days ago' "$survivor" 2>/dev/null || true
    (
        cd "$one" || exit 1
        env CARGO_TARGET_DIR="$TMPROOT/explicit-target" HOME="$FAKE_HOME" \
            XDG_CACHE_HOME="$FAKE_CACHE" AMPLIHACK_PRECOMMIT_CACHE_TTL_DAYS=7 \
            "$WRAPPER" true
    ) >/dev/null 2>&1 || true
    if [ -d "$survivor" ]; then
        record_pass "no sweep happens when the caller set CARGO_TARGET_DIR"
    else
        record_fail "no sweep happens when the caller set CARGO_TARGET_DIR" \
            "$survivor was deleted"
    fi
else
    printf 'skip touch -d unavailable: reclaim behaviour unverified\n'
fi

# The caution that cost a round of misdiagnosis: `fuser -m` reports on the whole
# filesystem, not the directory, so it calls every cache on a shared mount busy.
if grep -vE '^[[:space:]]*#' "$WRAPPER" | grep -qE '(^|[^[:alnum:]_-])fuser([^[:alnum:]_-]|$)'; then
    record_fail "the reclaim path does not use fuser" \
        "fuser -m reports on the FILESYSTEM, not the directory -- use lsof +D or cargo's .cargo-lock"
else
    record_pass "the reclaim path does not use fuser"
fi

# ---------------------------------------------------------------------------
# 4. A failing build says what the disk is doing.
# ---------------------------------------------------------------------------

run_failing() { # $1 = min-free threshold in GiB
    (
        cd "$one" || exit 1
        env -u CARGO_TARGET_DIR HOME="$FAKE_HOME" XDG_CACHE_HOME="$FAKE_CACHE" \
            AMPLIHACK_PRECOMMIT_CACHE_TTL_DAYS=0 \
            AMPLIHACK_PRECOMMIT_CACHE_MIN_FREE_GIB="$1" \
            "$WRAPPER" false 2>&1
    )
}

# A threshold nothing can satisfy stands in for the full disk.
if full_out="$(run_failing 999999999)"; then
    record_fail "a failing command still fails through the wrapper" "wrapper exited 0"
else
    record_pass "a failing command still fails through the wrapper"
fi
assert_contains "a full disk is named as a disk problem" "OUT OF DISK SPACE" "$full_out"
assert_contains "...and explicitly not as a compile error" "not a compile error" "$full_out"
assert_contains "...and names the cache directory" "$dir_one" "$full_out"
assert_contains "...and names the issue" "#1440" "$full_out"

# With space to spare a failure is a normal failure: one factual line, no siren.
plenty_out="$(run_failing 0)" || true
assert_contains "an ordinary failure still reports free space" "GiB free" "$plenty_out"
assert_absent "an ordinary failure does not cry disk-full" "OUT OF DISK SPACE" "$plenty_out"

# With a caller-supplied cache the wrapper still reports the disk, but must not
# offer to delete storage it does not own.
explicit_out="$(
    cd "$one" || exit 1
    env CARGO_TARGET_DIR="$TMPROOT/explicit-target" HOME="$FAKE_HOME" \
        XDG_CACHE_HOME="$FAKE_CACHE" AMPLIHACK_PRECOMMIT_CACHE_MIN_FREE_GIB=999999999 \
        "$WRAPPER" false 2>&1
)" || true
assert_contains "an explicit cache dir still gets the disk diagnosis" \
    "OUT OF DISK SPACE" "$explicit_out"
assert_absent "...but the wrapper never offers to delete storage it does not own" \
    "rm -rf" "$explicit_out"

# A successful run must stay silent.
ok_out="$(
    cd "$one" || exit 1
    env -u CARGO_TARGET_DIR HOME="$FAKE_HOME" XDG_CACHE_HOME="$FAKE_CACHE" \
        AMPLIHACK_PRECOMMIT_CACHE_TTL_DAYS=0 \
        AMPLIHACK_PRECOMMIT_CACHE_MIN_FREE_GIB=999999999 \
        "$WRAPPER" true 2>&1
)" || true
assert_eq "a successful run says nothing about the disk" "" "$ok_out"

# The wrapped command's exit status is the wrapper's exit status.
if (cd "$one" && env -u CARGO_TARGET_DIR HOME="$FAKE_HOME" XDG_CACHE_HOME="$FAKE_CACHE" \
        AMPLIHACK_PRECOMMIT_CACHE_TTL_DAYS=0 "$WRAPPER" sh -c 'exit 42' >/dev/null 2>&1); then
    code=0
else
    code=$?
fi
assert_eq "the wrapped command's exit code is preserved" "42" "$code"

# ---------------------------------------------------------------------------
# #1851: with no usable HOME the cache name under TMPDIR can be predicted, so a
# folder another user made there first is not built in. CI runs as one user, so
# a stand-in `id` makes this user the other one.
# ---------------------------------------------------------------------------

shared="$TMPROOT/shared"
other_user="$TMPROOT/other-user-bin"
mkdir -p "$shared" "$other_user"
printf '#!/bin/sh\necho 424242\n' > "$other_user/id"
chmod +x "$other_user/id"

fallback_target() { # $1 = PATH
    (
        cd "$one" || exit 1
        env -u CARGO_TARGET_DIR -u HOME -u XDG_CACHE_HOME -u AMPLIHACK_WORK_ROOT \
            -u AMPLIHACK_BUILD_TARGET_ROOT TMPDIR="$shared" PATH="$1" \
            AMPLIHACK_PRECOMMIT_CACHE_TTL_DAYS=0 \
            "$WRAPPER" printenv CARGO_TARGET_DIR
    ) 2>/dev/null
}

predictable="$shared/${dir_one##*/}"
assert_eq "the TMPDIR fallback reuses this user's cache" \
    "$predictable" "$(fallback_target "$PATH")"

foreign_used="$(fallback_target "$other_user:$PATH")" || foreign_used=""
case "$foreign_used" in
    "$predictable") record_fail "a folder another user holds is not built in (#1851)" \
        "used <$foreign_used>" ;;
    "$shared"/*) record_pass "a folder another user holds is not built in (#1851)" ;;
    *) record_fail "a folder another user holds is not built in (#1851)" "got <$foreign_used>" ;;
esac
assert_eq "the folder used instead is private" "700" \
    "$(stat -c '%a' "$foreign_used" 2>/dev/null || stat -f '%Lp' "$foreign_used" 2>/dev/null)"

# With no folder at the name nobody else holds it, and a TMPDIR that cannot be
# used never stops the wrapped command.
run_in_tmpdir() { # $1 = TMPDIR, $2 = PATH
    (
        cd "$one" || exit 1
        env -u CARGO_TARGET_DIR -u HOME -u XDG_CACHE_HOME -u AMPLIHACK_WORK_ROOT \
            -u AMPLIHACK_BUILD_TARGET_ROOT TMPDIR="$1" PATH="$2" \
            AMPLIHACK_PRECOMMIT_CACHE_TTL_DAYS=0 "$WRAPPER" echo RAN 2>/dev/null
    ) || true
}

assert_eq "a missing TMPDIR folder does not stop the command (#1851)" \
    "RAN" "$(run_in_tmpdir "$TMPROOT/absent/tmp" "$PATH")"
read_only="$TMPROOT/read-only"
mkdir -p "$read_only"
chmod 555 "$read_only"
assert_eq "a read-only TMPDIR does not stop the command (#1851)" \
    "RAN" "$(run_in_tmpdir "$read_only" "$PATH")"
chmod 755 "$read_only"
mkdir "$read_only/${dir_one##*/}"
chmod 555 "$read_only"
assert_eq "nor does one where no private folder can be made (#1851)" \
    "RAN" "$(run_in_tmpdir "$read_only" "$other_user:$PATH")"
chmod 755 "$read_only"

# A stand-in `find` makes only the predictable name another user's, so the
# folder made instead is this user's and the next call uses it again.
one_foreign="$TMPROOT/one-foreign-bin"
mkdir -p "$one_foreign"
printf '#!/bin/sh\n[ "$1" = "%s" ] && exit 0\nexec %s "$@"\n' \
    "$predictable" "$(command -v find)" > "$one_foreign/find"
chmod +x "$one_foreign/find"
first_private="$(fallback_target "$one_foreign:$PATH")" || first_private=""
assert_eq "a second call reuses the private folder (#1851)" \
    "$first_private" "$(fallback_target "$one_foreign:$PATH")"

# The resolved path is checked only for a link that resolves. A relative TMPDIR
# and a plain file of this user's at the name name no other user.
mkdir -p "$one/relative-tmp"
relative_target() {
    (
        cd "$one" || exit 1
        env -u CARGO_TARGET_DIR -u HOME -u XDG_CACHE_HOME -u AMPLIHACK_WORK_ROOT \
            -u AMPLIHACK_BUILD_TARGET_ROOT TMPDIR=relative-tmp \
            AMPLIHACK_PRECOMMIT_CACHE_TTL_DAYS=0 \
            "$WRAPPER" printenv CARGO_TARGET_DIR
    ) 2>&1
}
relative_first="$(relative_target)" || relative_first=""
relative_second="$(relative_target)" || relative_second=""
assert_eq "a relative TMPDIR keeps the same folder on the second call (#1851)" \
    "$relative_first" "$relative_second"
assert_absent "and names no other user (#1851)" "another user" "$relative_second"

own_file="$TMPROOT/own-file"
mkdir -p "$own_file"
: > "$own_file/${dir_one##*/}"
own_file_out="$(
    cd "$one" || exit 1
    env -u CARGO_TARGET_DIR -u HOME -u XDG_CACHE_HOME -u AMPLIHACK_WORK_ROOT \
        -u AMPLIHACK_BUILD_TARGET_ROOT TMPDIR="$own_file" \
        AMPLIHACK_PRECOMMIT_CACHE_TTL_DAYS=0 "$WRAPPER" echo RAN 2>&1
)" || own_file_out=""
assert_contains "a plain file at the name does not stop the command (#1851)" \
    "RAN" "$own_file_out"
assert_absent "nor is it called another user's (#1851)" "another user" "$own_file_out"

echo
echo "passed: $pass, failed: $fail"
[ "$fail" -eq 0 ]
