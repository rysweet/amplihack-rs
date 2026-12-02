#!/usr/bin/env bash
# Behaviour test (issue #1921): the status line counts a session's tokens from
# the new transcript lines only.
#
# amplifier-bundle/tools/statusline.sh keeps a small state file per transcript
# (device, inode, byte offset reached, running total) and reads only the bytes
# after the offset on each refresh. This test runs the whole script on
# transcripts it writes itself, with a private HOME and XDG_CACHE_HOME, and
# checks the totals and offsets in the state file and the file modes. Where no
# state file is kept (no usable stat) or the count fails, it checks the total
# the status line prints, taken as a number from its output.
#
# Every total is checked two ways: against the sum of the numbers the test
# wrote, and against the four-grep count the script used before #1921, run over
# the transcript's complete lines.
#
# The script must run on macOS (bash 3.2, BSD stat, tail, head), so CI runs
# this test there with /bin/bash as well as on Linux.

set -uo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SCRIPT="$ROOT/amplifier-bundle/tools/statusline.sh"
BASH_BIN="${BASH:-bash}"

WORK="$(mktemp -d)" || { echo "FAIL: mktemp -d" >&2; exit 1; }
trap 'rm -rf "$WORK"' EXIT

FAILURES=0
CHECKS=0

check_eq() {
    CHECKS=$((CHECKS + 1))
    if [ "$2" != "$3" ]; then
        echo "FAIL: $1: expected [$3], got [$2]" >&2
        FAILURES=$((FAILURES + 1))
    fi
}

# Prints "mode" (octal permission bits) of $1 with GNU or BSD stat.
file_mode() {
    stat -c '%a' "$1" 2>/dev/null || stat -f '%Lp' "$1" 2>/dev/null
}

# Prints "inode" of $1 with GNU or BSD stat.
file_inode() {
    stat -c '%i' "$1" 2>/dev/null || stat -f '%i' "$1" 2>/dev/null
}

file_size() {
    wc -c < "$1" | tr -d ' '
}

# The count the script made before #1921: four full grep passes. Run over the
# complete lines of $1 only.
four_grep_count() {
    local prefix="$WORK/prefix" bytes
    bytes=$(complete_bytes "$1")
    head -c "$bytes" "$1" > "$prefix"
    local key sum=0 part
    for key in input_tokens output_tokens cache_read_input_tokens cache_creation_input_tokens; do
        part=$(grep -o "\"$key\"[[:space:]]*:[[:space:]]*[0-9]*" "$prefix" | grep -o '[0-9]*$' | awk '{s+=$1} END {printf "%.0f", s+0}')
        sum=$((sum + part))
    done
    echo "$sum"
}

# Bytes of $1 up to and including its last newline.
complete_bytes() {
    local size last
    size=$(file_size "$1")
    if [ "$size" -eq 0 ]; then
        echo 0
        return
    fi
    last=$(tail -c 1 "$1" | od -An -c | tr -d ' ')
    if [ "$last" = '\n' ]; then
        echo "$size"
        return
    fi
    # Length of the partial last line, then subtract it.
    local partial
    partial=$(tail -n 1 "$1" | wc -c | tr -d ' ')
    # tail -n 1 of an unterminated line prints it without a newline.
    echo $((size - partial))
}

# Runs the status line for transcript $1 in a private environment, with
# directory $2 (if given) first on PATH. Its output is kept in $WORK/out and
# its stderr in $WORK/err.
refresh() {
    local path="$PATH"
    [ -n "${2:-}" ] && path="$2:$PATH"
    env -u AMPLIHACK_HOME -u CODEX_HOME \
        HOME="$WORK/home" XDG_CACHE_HOME="$WORK/cache" PATH="$path" \
        "$BASH_BIN" "$SCRIPT" > "$WORK/out" 2> "$WORK/err" <<EOF
{"cwd":"$WORK/home","model":{"id":"test-model","display_name":"Test"},"transcript_path":"$1","cost":{"total_cost_usd":0,"total_duration_ms":0}}
EOF
    local rc=$?
    check_eq "status line exit status" "$rc" "0"
}

# Prints the token total from the last refresh's output: the first whole number
# once colour codes and the decimal cost are removed, or 0 when there is none
# (the status line shows no figure for 0). The directory shows as "~" and the
# model name holds no digits, so this is the token figure. Totals below 1000
# are printed exactly; the tests that use this keep to them.
printed_total() {
    local n
    n=$(LC_ALL=C sed -e "s/$(printf '\033')\\[[0-9;]*m//g" -e 's/[0-9]*\.[0-9]*//g' "$WORK/out" |
        awk '!done && match($0, /[0-9][0-9]*/) { print substr($0, RSTART, RLENGTH); done = 1 }')
    echo "${n:-0}"
}

STATE_DIR="$WORK/cache/amplihack/statusline-tokens"

# Prints the one state file (the test uses one transcript path at a time).
state_file() {
    local f found=""
    for f in "$STATE_DIR"/*; do
        [ -f "$f" ] && found="$f"
    done
    echo "$found"
}

state_field() {
    local f
    f=$(state_file)
    [ -n "$f" ] || { echo "none"; return; }
    awk -v n="$1" '{print $n}' "$f"
}

# Checks the state total equals the written sum and the four-grep count, and
# the state offset equals the complete-line length of the transcript.
check_total() {
    local label="$1" transcript="$2" expected="$3"
    check_eq "$label: state total equals the numbers written" "$(state_field 4)" "$expected"
    check_eq "$label: state total equals the four-grep count" "$(state_field 4)" "$(four_grep_count "$transcript")"
    check_eq "$label: state offset equals the complete-line bytes" "$(state_field 3)" "$(complete_bytes "$transcript")"
    check_eq "$label: state inode equals the transcript inode" "$(state_field 2)" "$(file_inode "$transcript")"
}

reset_state() {
    rm -rf "$WORK/cache" "$WORK/home"
    mkdir -p "$WORK/home"
}

T="$WORK/session/transcript.jsonl"
mkdir -p "$WORK/session"

# Lines with several fields per line, the cache field next to input_tokens,
# spaces around the colon, a field with no digits, and a value above 2^31.
LINE1='{"usage":{"input_tokens":10,"output_tokens":20,"cache_read_input_tokens":300,"cache_creation_input_tokens":4000}}'
SUM1=4330
LINE2='{"usage":{"input_tokens" : 5, "output_tokens":  7}, "note":"input_tokens 99"}'
SUM2=12
LINE3='{"usage":{"cache_read_input_tokens":3000000000,"input_tokens":"x"}}'
SUM3=3000000000
LINE4='{"a":{"input_tokens":1},"b":{"input_tokens":2,"output_tokens":3}}'
SUM4=6
# Non-ASCII text, as Claude transcripts carry: two-, three- and four-byte UTF-8
# characters. awk's length() is not used for bytes, so an awk that counts
# characters must still store the byte offset (see section 11).
LINE5='{"text":"café ✓ naïve — 日本語 🚀","usage":{"input_tokens":11,"output_tokens":22}}'
SUM5=33

# 1. Several appends: the incremental total equals a full recount.
reset_state
printf '%s\n' "$LINE1" > "$T"
refresh "$T"
check_total "first refresh" "$T" "$SUM1"
check_eq "LINE5 has more bytes than characters" "$([ "$(printf '%s' "$LINE5" | wc -c | tr -d ' ')" -gt 80 ] && echo yes)" "yes"
check_eq "state directory is private" "$(file_mode "$STATE_DIR")" "700"
check_eq "state file is private" "$(file_mode "$(state_file)")" "600"
printf '%s\n%s\n' "$LINE5" "$LINE2" >> "$T"
refresh "$T"
check_total "after second append (non-ASCII line)" "$T" $((SUM1 + SUM5 + SUM2))
refresh "$T"
check_total "idle refresh after a non-ASCII line" "$T" $((SUM1 + SUM5 + SUM2))
printf '%s\n%s\n' "$LINE3" "$LINE4" >> "$T"
refresh "$T"
check_total "after third append" "$T" $((SUM1 + SUM5 + SUM2 + SUM3 + SUM4))

# State holds numbers only: exactly four numeric fields.
STATE_LINE="$(cat "$(state_file)")"
case "$STATE_LINE" in
    *[!0-9\ ]*) check_eq "state holds digits and spaces only" "$STATE_LINE" "four numbers" ;;
esac
check_eq "state has four fields" "$(awk '{print NF}' "$(state_file)")" "4"
check_eq "state has one line" "$(wc -l < "$(state_file)" | tr -d ' ')" "1"

# 2. A partial last line is not counted until it is complete, including one
# that ends part-way through a multibyte character.
BASE2=$((SUM1 + SUM5 + SUM2 + SUM3 + SUM4))
printf '%s' '{"input_tokens": 5' >> "$T"
refresh "$T"
check_total "with a partial last line" "$T" "$BASE2"
printf '%s\n' '0}' >> "$T"
refresh "$T"
check_total "after the partial line is completed" "$T" $((BASE2 + 50))
# "✓" is e2 9c 93: write the first two bytes, then the rest of the line.
printf '{"t":"ok \342\234' >> "$T"
refresh "$T"
check_total "with a partial last line cut inside a character" "$T" $((BASE2 + 50))
printf '\223 é","output_tokens":9}\n' >> "$T"
refresh "$T"
check_total "after the cut character is completed" "$T" $((BASE2 + 50 + 9))
printf '%s\n%s\n' "$LINE5" "$LINE5" >> "$T"
refresh "$T"
check_total "after two more non-ASCII lines" "$T" $((BASE2 + 50 + 9 + 2 * SUM5))

# 3a. A replaced transcript (new inode) is counted again from zero. The new file
# is longer than the stored offset, so only the inode shows the change.
NEW="$WORK/session/new.jsonl"
: > "$NEW"
i=0
while [ $i -lt 20 ]; do
    printf '%s\n' "$LINE4" >> "$NEW"
    i=$((i + 1))
done
OLD_INODE=$(file_inode "$T")
mv -f "$NEW" "$T"
check_eq "replacement has a new inode" "$([ "$(file_inode "$T")" != "$OLD_INODE" ] && echo yes)" "yes"
refresh "$T"
check_total "after replacement" "$T" $((20 * SUM4))

# 3b. A truncated transcript (same inode, shorter) is counted again from zero.
SAME_INODE=$(file_inode "$T")
printf '%s\n' "$LINE2" > "$T"
check_eq "truncation keeps the inode" "$(file_inode "$T")" "$SAME_INODE"
refresh "$T"
check_total "after truncation" "$T" "$SUM2"

# 4. A missing or corrupt state file gives the same total as a full recount.
printf '%s\n%s\n%s\n' "$LINE1" "$LINE3" "$LINE4" >> "$T"
FULL=$((SUM2 + SUM1 + SUM3 + SUM4))
rm -f "$(state_file)"
refresh "$T"
check_total "with no state file" "$T" "$FULL"
SF="$(state_file)"
for corrupt in "garbage" "1 2 3" "1 2 3 4 5" "a b c d" "" \
    "$(state_field 1) $(state_field 2) 99999999999999999999 1" \
    "$(state_field 1) $(state_field 2) 999999 1" \
    "$(state_field 1) $(state_field 2) -5 1"; do
    printf '%s\n' "$corrupt" > "$SF"
    refresh "$T"
    check_total "with corrupt state [$corrupt]" "$T" "$FULL"
done
# An unreadable state file is the same as none (skipped when running as root,
# which reads it anyway).
if [ "$(id -u)" != "0" ]; then
    chmod 000 "$SF"
    refresh "$T"
    chmod 600 "$SF" 2>/dev/null
    check_total "with an unreadable state file" "$T" "$FULL"
    check_eq "unreadable state file: stderr empty" "$(cat "$WORK/err")" ""
fi

# 5. The second refresh of an unchanged transcript reads none of its bytes.
reset_state
printf '%s\n%s\n' "$LINE1" "$LINE1" > "$T"
refresh "$T"
check_total "before the in-place overwrite" "$T" $((2 * SUM1))
OFFSET_BEFORE=$(state_field 3)
refresh "$T"
check_eq "unchanged transcript: offset unchanged" "$(state_field 3)" "$OFFSET_BEFORE"
check_eq "unchanged transcript: total unchanged" "$(state_field 4)" $((2 * SUM1))
# Overwrite the counted value 4000 with 9999 in place: same size, same inode.
SIZE_BEFORE=$(file_size "$T")
POS=$(awk -v s="$LINE1" 'BEGIN { print index(s, "4000") - 1 }')
printf '9999' | dd of="$T" bs=1 seek="$POS" conv=notrunc 2>/dev/null
check_eq "overwrite kept the size" "$(file_size "$T")" "$SIZE_BEFORE"
check_eq "overwrite changed the content" "$(grep -c 9999 "$T")" "1"
refresh "$T"
check_eq "overwritten bytes were not read again: total" "$(state_field 4)" $((2 * SUM1))
check_eq "overwritten bytes were not read again: offset" "$(state_field 3)" "$OFFSET_BEFORE"
printf '%s\n' "$LINE4" >> "$T"
refresh "$T"
check_eq "append after overwrite adds only the new line" "$(state_field 4)" $((2 * SUM1 + SUM4))
check_eq "append after overwrite: offset" "$(state_field 3)" "$(file_size "$T")"

# 6. A missing transcript and an empty one write no wrong state.
reset_state
refresh "$WORK/session/absent.jsonl"
check_eq "missing transcript: no state file" "$(state_file)" ""
: > "$T"
refresh "$T"
check_eq "empty transcript: total" "$(state_field 4)" "0"
check_eq "empty transcript: offset" "$(state_field 3)" "0"

# 7. No temporary files are left in the state directory.
LEFT=$(ls -A "$STATE_DIR" | grep -c '^\.tmp\.' || true)
check_eq "no temporary files left" "$LEFT" "0"

# 8. With no usable stat the whole file is counted once and no state is kept.
# A stat that prints nothing comes first on PATH.
reset_state
NOSTAT="$WORK/nostat-bin"
mkdir -p "$NOSTAT"
printf '#!/bin/sh\nexit 0\n' > "$NOSTAT/stat"
chmod 755 "$NOSTAT/stat"
check_eq "stub stat prints nothing" "$(PATH="$NOSTAT:$PATH" stat -c '%i' "$T" 2>&1)" ""
printf '%s\n%s\n%s\n' "$LINE2" "$LINE4" "$LINE4" > "$T"
printf '%s' '{"input_tokens": 700' >> "$T"
NOSTAT_SUM=$((SUM2 + 2 * SUM4))
refresh "$T" "$NOSTAT"
check_eq "no stat: printed total equals the numbers written" "$(printed_total)" "$NOSTAT_SUM"
check_eq "no stat: printed total equals the four-grep count" "$(printed_total)" "$(four_grep_count "$T")"
check_eq "no stat: no state directory" "$([ -e "$STATE_DIR" ] && echo present || echo absent)" "absent"
# The full read on every refresh is silent unless AMPLIHACK_STATUSLINE_DEBUG is
# set, when it is reported on stderr. Only the presence of stderr output is
# checked, never its wording, so the message can be reworded freely.
nostat_stderr() {
    printf '{"cwd":"%s","model":{"id":"m","display_name":"Test"},"transcript_path":"%s"}\n' "$WORK/home" "$T" |
        env -u AMPLIHACK_HOME -u CODEX_HOME -u AMPLIHACK_STATUSLINE_DEBUG HOME="$WORK/home" XDG_CACHE_HOME="$WORK/cache" \
            PATH="$NOSTAT:$PATH" "$@" "$BASH_BIN" "$SCRIPT" 2>&1 >/dev/null
}
check_eq "no stat: debug unset leaves stderr empty" "$([ -z "$(nostat_stderr)" ] && echo empty || echo non-empty)" "empty"
check_eq "no stat: debug set writes to stderr" "$([ -n "$(nostat_stderr env AMPLIHACK_STATUSLINE_DEBUG=1)" ] && echo non-empty || echo empty)" "non-empty"
refresh "$T" "$NOSTAT"
check_eq "no stat: second refresh prints the same total" "$(printed_total)" "$NOSTAT_SUM"
# The same transcript with stat available prints and stores the same total.
refresh "$T"
check_eq "with stat: printed total equals the no-stat total" "$(printed_total)" "$NOSTAT_SUM"
check_total "with stat after the no-stat runs" "$T" "$NOSTAT_SUM"

# 9. When the count fails, the previous total is printed and the state is kept.
# An awk that fails only for the counting program (the one given base=) comes
# first on PATH; every other awk call goes to the real awk.
REAL_AWK="$(command -v awk)"
FAILAWK="$WORK/failawk-bin"
mkdir -p "$FAILAWK"
{
    echo '#!/bin/sh'
    echo 'for a in "$@"; do'
    echo '    case "$a" in base=*) exit 1 ;; esac'
    echo 'done'
    echo "exec '$REAL_AWK' \"\$@\""
} > "$FAILAWK/awk"
chmod 755 "$FAILAWK/awk"
BEFORE_FAIL_OFFSET=$(state_field 3)
BEFORE_FAIL_TOTAL=$(state_field 4)
check_eq "previous total is below 1000 and not 0" "$([ "$BEFORE_FAIL_TOTAL" -gt 0 ] && [ "$BEFORE_FAIL_TOTAL" -lt 1000 ] && echo yes)" "yes"
# Complete the partial line left by section 8 (700) and add one more line.
printf '}\n%s\n' "$LINE4" >> "$T"
FAIL_ADDED=$((700 + SUM4))
refresh "$T" "$FAILAWK"
check_eq "count fails: printed total is the previous total" "$(printed_total)" "$BEFORE_FAIL_TOTAL"
check_eq "count fails: state total unchanged" "$(state_field 4)" "$BEFORE_FAIL_TOTAL"
check_eq "count fails: state offset unchanged" "$(state_field 3)" "$BEFORE_FAIL_OFFSET"
refresh "$T"
check_eq "after the failure: printed total includes the new lines" "$(printed_total)" $((BEFORE_FAIL_TOTAL + FAIL_ADDED))
check_total "after the failure" "$T" $((BEFORE_FAIL_TOTAL + FAIL_ADDED))
# With no state, a failed count prints no total and writes no state.
reset_state
refresh "$T" "$FAILAWK"
check_eq "count fails with no state: printed total" "$(printed_total)" "0"
check_eq "count fails with no state: no state file" "$(state_file)" ""

# 10. Starting a new state file prunes old ones: state files not written for
# more than 30 days and temporary files more than 60 minutes old are removed,
# newer ones are kept.
reset_state
printf '%s\n' "$LINE4" > "$T"
refresh "$T"
CURRENT="$(state_file)"
touch -t 202001010000 "$STATE_DIR/1-1" "$STATE_DIR/.tmp.old"
touch "$STATE_DIR/2-2" "$STATE_DIR/.tmp.new"
touch -t 202001010000 "$CURRENT"
# An idle refresh starts no state file, so it prunes nothing.
refresh "$T"
check_eq "idle refresh: old state file kept" "$([ -e "$STATE_DIR/1-1" ] && echo kept || echo removed)" "kept"
OTHER="$WORK/session/other.jsonl"
printf '%s\n' "$LINE2" > "$OTHER"
refresh "$OTHER"
check_eq "old state file removed" "$([ -e "$STATE_DIR/1-1" ] && echo kept || echo removed)" "removed"
check_eq "old temporary file removed" "$([ -e "$STATE_DIR/.tmp.old" ] && echo kept || echo removed)" "removed"
check_eq "recent state file kept" "$([ -e "$STATE_DIR/2-2" ] && echo kept || echo removed)" "kept"
check_eq "recent temporary file kept" "$([ -e "$STATE_DIR/.tmp.new" ] && echo kept || echo removed)" "kept"
check_eq "old state file of an idle transcript removed" "$([ -e "$CURRENT" ] && echo kept || echo removed)" "removed"
NEW_STATE_FILES=0
for f in "$STATE_DIR"/*; do
    case "${f##*/}" in 1-1|2-2) ;; *) [ -f "$f" ] && NEW_STATE_FILES=$((NEW_STATE_FILES + 1)) ;; esac
done
check_eq "the new transcript has a state file" "$NEW_STATE_FILES" "1"
# A pruned transcript is counted again from the start, with the right total.
printf '%s\n' "$LINE4" >> "$T"
refresh "$T"
check_eq "pruned transcript recounted: printed total" "$(printed_total)" $((2 * SUM4))

# 11. An awk whose length() counts characters, not bytes, gives the same totals
# and byte offsets. gawk or the BSD awk under a UTF-8 locale stands in for one:
# a wrapper on PATH runs the real awk with LC_ALL set to such a locale, which
# overrides the script's LC_ALL=C. Skipped, with a note, when no locale on this
# host makes the real awk count characters.
CHARAWK="$WORK/charawk-bin"
mkdir -p "$CHARAWK"
CHAR_LOCALE=""
for loc in C.UTF-8 C.utf8 en_US.UTF-8 en_US.utf8; do
    if [ "$(printf 'é\n' | LC_ALL="$loc" "$REAL_AWK" '{ print length($0) }' 2>/dev/null)" = "1" ]; then
        CHAR_LOCALE="$loc"
        break
    fi
done
if [ -n "$CHAR_LOCALE" ]; then
    {
        echo '#!/bin/sh'
        echo "LC_ALL='$CHAR_LOCALE'; export LC_ALL"
        echo "exec '$REAL_AWK' \"\$@\""
    } > "$CHARAWK/awk"
    chmod 755 "$CHARAWK/awk"
    check_eq "wrapper awk counts characters" "$(printf 'é\n' | LC_ALL=C "$CHARAWK/awk" '{ print length($0) }')" "1"
    reset_state
    printf '%s\n%s\n' "$LINE5" "$LINE1" > "$T"
    refresh "$T" "$CHARAWK"
    check_total "character awk: first refresh" "$T" $((SUM5 + SUM1))
    printf '%s\n' "$LINE5" >> "$T"
    printf '{"t":"\342\234' >> "$T"
    refresh "$T" "$CHARAWK"
    check_total "character awk: append and partial line" "$T" $((2 * SUM5 + SUM1))
    refresh "$T" "$CHARAWK"
    check_total "character awk: idle refresh counts nothing twice" "$T" $((2 * SUM5 + SUM1))
    printf '\223","input_tokens":4}\n' >> "$T"
    refresh "$T" "$CHARAWK"
    check_total "character awk: partial line completed" "$T" $((2 * SUM5 + SUM1 + 4))
else
    echo "note: no UTF-8 locale makes $REAL_AWK count characters; section 11 skipped" >&2
fi

if [ "$FAILURES" -ne 0 ]; then
    echo "issue #1921 statusline incremental tokens: $FAILURES of $CHECKS checks failed" >&2
    exit 1
fi
echo "issue #1921 statusline incremental tokens: all $CHECKS checks passed (bash ${BASH_VERSION})"
