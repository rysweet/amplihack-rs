#!/bin/sh
# Move the change-log entries a release adds into CHANGELOG.md (issue #3700).
# Usage, from the repository root of a checkout of the released commit, with
# its history and tags: scripts/release-changelog.sh MAJOR.MINOR.PATCH YYYY-MM-DD
#
# A change-log entry is a file changelog.d/*.md, one per pull request, so two
# open pull requests never change the same lines. The release job runs this
# script on the stamp commit, which is pushed only as a tag: main keeps its
# entry files after a release. An entry file that already existed at the merge
# base of HEAD and the newest vM.N.P tag below vX was in an earlier release, so
# it stays where it is. Every other entry is written, in file-name order, into
# one `## [X] - DATE` section above the first `## [` heading of CHANGELOG.md,
# and removed. The changes are staged in the index. With no such entry,
# nothing is written.
# Exit: 0 moved, or nothing to move; 1 failed; 2 usage (nothing written).
set -eu
export LC_ALL=C
SEMVER='(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)'
X=${1-}
D=${2-}
case $X in *[!0-9.]*) X=invalid ;; esac
case $D in *[!0-9-]*) D=invalid ;; esac
if [ "$#" -ne 2 ] || ! printf '%s\n' "$X" | grep -Eqx "$SEMVER" ||
    ! printf '%s\n' "$D" | grep -Eqx '[0-9]{4}-[0-9]{2}-[0-9]{2}'; then
    echo "usage: release-changelog.sh MAJOR.MINOR.PATCH YYYY-MM-DD (got '$X' '$D')" >&2
    exit 2
fi
fail() { echo "release-changelog: error: $*" >&2; exit 1; }
[ -f CHANGELOG.md ] || fail "run from the repository root: there is no CHANGELOG.md"
ENTRIES=$(git ls-tree --name-only HEAD -- changelog.d/) || fail "cannot list changelog.d/ at HEAD"
TAGS=$(git tag --list 'v[0-9]*') || fail "cannot list the release tags"
# The previous release is the newest vM.N.P tag that sorts below vX.
PREV=$(printf '%s\n' "$TAGS" | awk -v x="$X" '
    function key(v, a) { split(v, a, "."); return sprintf("%09d.%09d.%09d", a[1], a[2], a[3]) }
    BEGIN { k = key(x) }
    /^v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$/ {
        c = key(substr($0, 2)); if (c < k && c > best) { best = c; prev = $0 }
    }
    END { print prev }')
RELEASED=
if [ -n "$PREV" ]; then
    BASE=$(git merge-base HEAD "$PREV") ||
        fail "no merge base of HEAD and $PREV; the checkout needs the full history and the tags"
    RELEASED=$(git ls-tree --name-only "$BASE" -- changelog.d/) ||
        fail "cannot list changelog.d/ at $BASE"
fi
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
: >"$TMP/moved"
: >"$TMP/section"
printf '%s\n' "$ENTRIES" >"$TMP/entries"
while IFS= read -r f; do
    case $f in changelog.d/*.md) ;; *) continue ;; esac
    if printf '%s\n' "$RELEASED" | grep -Fqx -- "$f"; then continue; fi
    [ -f "$f" ] || fail "$f is in HEAD but not in the working tree"
    # The entry's text, without leading or trailing blank lines.
    awk 'NF { while (blank > 0) { print ""; blank-- } started = 1; print; next }
        started { blank++ }' "$f" >"$TMP/entry"
    [ -s "$TMP/entry" ] || fail "$f has no text"
    { echo; cat "$TMP/entry"; } >>"$TMP/section"
    printf '%s\n' "$f" >>"$TMP/moved"
done <"$TMP/entries"
if [ ! -s "$TMP/moved" ]; then
    echo "no change-log entry since ${PREV:-the first commit}; CHANGELOG.md unchanged"
    exit 0
fi
awk -v head="## [$X] - $D" -v section="$TMP/section" '
    function put() { print head; while ((getline line < section) > 0) print line; done = 1 }
    !done && /^## \[/ { put(); print "" }
    { print }
    END { if (!done) { print ""; put() } }' CHANGELOG.md >"$TMP/CHANGELOG.md" ||
    fail "cannot write the release section"
cat "$TMP/CHANGELOG.md" >CHANGELOG.md
git add -- CHANGELOG.md
while IFS= read -r f; do git rm -q -- "$f"; done <"$TMP/moved"
echo "change-log entries moved into $X: $(wc -l <"$TMP/moved" | tr -d ' ') (previous release: ${PREV:-none})"
