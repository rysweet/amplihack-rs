#!/usr/bin/env bash
# Move the change-log entries a release adds into CHANGELOG.md (issue #3700).
# Usage, from the repository root of a checkout of the released commit, with
# its history and tags: bash scripts/release-changelog.sh MAJOR.MINOR.PATCH YYYY-MM-DD
#
# A change-log entry is a file changelog.d/*.md, one per pull request, so two
# open pull requests never change the same lines. The release job runs this
# script on the stamp commit, which is pushed only as a tag: main keeps its
# entry files after a release. An entry file that already existed at the merge
# base of HEAD and the newest vM.N.P tag below vX was in an earlier release, so
# it stays where it is; if it changed since then, one line names it, as no
# release moves that change. Every other entry is written, in file-name
# order, into one `## [X] - DATE` section above the first `## [` heading of
# CHANGELOG.md, and removed. The changes are staged in the index. With no
# such entry, nothing is written. Without a vM.N.P tag below vX, or without a
# merge base of HEAD and that tag, the script cannot tell which entries are
# new: it moves none, says why in one line and exits 0, so the release still
# stamps and tags.
# Entry names are read NUL-separated and taken literally, so an entry is moved
# whatever bytes its name holds. Anything new in changelog.d/ other than a
# regular file with text whose name ends in .md, such as an empty entry, a
# directory or a name ending in .txt, is not moved: it stays in changelog.d/,
# one line names it, and the other entries are moved. The content of an entry
# never stops a release.
# Each of these lines, and the line for a release with no entry to move, is
# a GitHub Actions warning, so it is shown on the summary of a release run
# that passes.
# Exit: 0 moved, nothing to move, or no previous release to compare with
# (nothing written); 1 failed; 2 usage (nothing written).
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
warn() { echo "::warning::release-changelog: $*" >&2; }
skip() {
    warn "$*; no change-log entry moved and CHANGELOG.md unchanged"
    exit 0
}
[ -f CHANGELOG.md ] || fail "run from the repository root: there is no CHANGELOG.md"
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
# Each record is "MODE TYPE OBJECT<TAB>NAME<NUL>", the name unquoted.
git ls-tree -z HEAD -- changelog.d/ >"$TMP/entries" ||
    fail "cannot list changelog.d/ at HEAD"
TAGS=$(git tag --list 'v[0-9]*') || skip "cannot list the release tags"
# The previous release is the newest vM.N.P tag below vX, in numeric order.
PREV=$(printf '%s\n' "$TAGS" | awk -v x="$X" '
    function key(v, a) { split(v, a, "."); return sprintf("%09d.%09d.%09d", a[1], a[2], a[3]) }
    BEGIN { k = key(x) }
    /^v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$/ {
        c = key(substr($0, 2)); if (c < k && c > best) { best = c; prev = $0 }
    }
    END { print prev }')
[ -n "$PREV" ] || skip "no vM.N.P tag below v$X to tell which entries are new"
BASE=$(git merge-base HEAD "$PREV") ||
    skip "no merge base of HEAD and $PREV; the checkout needs the full history and the tags"
: >"$TMP/section"
moved=()
TAB=$'\t'
while IFS= read -r -d '' line; do
    f=${line#*"$TAB"}
    meta=${line%%"$TAB"*}
    read -r mode type object <<<"$meta"
    # The name as one line of shell-quoted text: a control character in it
    # cannot start another line of the job log.
    printf -v shown '%q' "$f"
    # An entry present at the merge base was in the previous release, and
    # one unchanged since then is passed over. A directory is new when
    # anything in it changed since then. A file that changed since then is
    # not moved, as that release may already hold its earlier text.
    if was=$(git rev-parse -q --verify "$BASE:$f" 2>/dev/null); then
        [ "$was" != "$object" ] || continue
        if [ "$type" != tree ]; then
            warn "$shown is not moved: it changed after an earlier release had it; write the change in a new entry file"
            continue
        fi
    fi
    if [ "$type" != blob ] || { [ "$mode" != 100644 ] && [ "$mode" != 100755 ]; }; then
        warn "$shown is not moved: it is not a regular file"
        continue
    fi
    case $f in
        changelog.d/*.md) ;;
        *) warn "$shown is not moved: its name does not end in .md"; continue ;;
    esac
    git cat-file blob "$object" >"$TMP/blob" || fail "cannot read $shown at HEAD"
    # The entry's text, without leading or trailing blank lines.
    awk 'NF { while (blank > 0) { print ""; blank-- } started = 1; print; next }
        started { blank++ }' "$TMP/blob" >"$TMP/entry"
    if [ ! -s "$TMP/entry" ]; then
        warn "$shown is not moved: it has no text; write the text in a new entry file"
        continue
    fi
    { echo; cat "$TMP/entry"; } >>"$TMP/section"
    moved+=("$f")
done <"$TMP/entries"
if [ "${#moved[@]}" -eq 0 ]; then
    warn "no change-log entry to move since $PREV; CHANGELOG.md unchanged"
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
# Literal: a name holding * ? or [ is not a pattern for other entries.
git --literal-pathspecs rm -q -- "${moved[@]}"
echo "change-log entries moved into $X: ${#moved[@]} (previous release: $PREV)"
