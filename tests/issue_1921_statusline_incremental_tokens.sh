#!/usr/bin/env bash
# Behaviour test (issue #1921): the status line counts a session's tokens from
# the new transcript lines only.
#
# amplifier-bundle/tools/statusline.sh keeps a small state file per transcript
# (device, inode, byte offset reached, running total) and reads only the bytes
# after the offset on each refresh. This test runs the whole script on
# transcripts it writes itself, with a private HOME and XDG_CACHE_HOME, and
# checks the totals and offsets in the state file and the file modes. It checks
# no printed text.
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

# Runs the status line for transcript $1 in a private environment.
refresh() {
    env -u AMPLIHACK_HOME -u CODEX_HOME \
        HOME="$WORK/home" XDG_CACHE_HOME="$WORK/cache" \
        "$BASH_BIN" "$SCRIPT" > /dev/null 2>&1 <<EOF
{"cwd":"$WORK/home","model":{"id":"test-model","display_name":"Test"},"transcript_path":"$1","cost":{"total_cost_usd":0,"total_duration_ms":0}}
EOF
    local rc=$?
    check_eq "status line exit status" "$rc" "0"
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

# 1. Several appends: the incremental total equals a full recount.
reset_state
printf '%s\n' "$LINE1" > "$T"
refresh "$T"
check_total "first refresh" "$T" "$SUM1"
check_eq "state directory is private" "$(file_mode "$STATE_DIR")" "700"
check_eq "state file is private" "$(file_mode "$(state_file)")" "600"
printf '%s\n' "$LINE2" >> "$T"
refresh "$T"
check_total "after second append" "$T" $((SUM1 + SUM2))
printf '%s\n%s\n' "$LINE3" "$LINE4" >> "$T"
refresh "$T"
check_total "after third append" "$T" $((SUM1 + SUM2 + SUM3 + SUM4))

# State holds numbers only: exactly four numeric fields.
STATE_LINE="$(cat "$(state_file)")"
case "$STATE_LINE" in
    *[!0-9\ ]*) check_eq "state holds digits and spaces only" "$STATE_LINE" "four numbers" ;;
esac
check_eq "state has four fields" "$(awk '{print NF}' "$(state_file)")" "4"
check_eq "state has one line" "$(wc -l < "$(state_file)" | tr -d ' ')" "1"

# 2. A partial last line is not counted until it is complete.
printf '%s' '{"input_tokens": 5' >> "$T"
refresh "$T"
check_total "with a partial last line" "$T" $((SUM1 + SUM2 + SUM3 + SUM4))
printf '%s\n' '0}' >> "$T"
refresh "$T"
check_total "after the partial line is completed" "$T" $((SUM1 + SUM2 + SUM3 + SUM4 + 50))
BEFORE_REPLACE_TOTAL=$((SUM1 + SUM2 + SUM3 + SUM4 + 50))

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

if [ "$FAILURES" -ne 0 ]; then
    echo "issue #1921 statusline incremental tokens: $FAILURES of $CHECKS checks failed" >&2
    exit 1
fi
echo "issue #1921 statusline incremental tokens: all $CHECKS checks passed (bash ${BASH_VERSION})"
