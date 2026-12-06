#!/usr/bin/env bash
# shellcheck source-path=SCRIPTDIR
# test-issue-3678-public-text-deny.sh: the merge step checks the squash title,
# the squash message and the PR description against the terms in the file
# that AMPLIHACK_PUBLIC_TEXT_DENY_FILE names (issue #3678).
#
# Each case runs autodrive_merge from amplifier-bundle/tools/autodrive_merge.sh
# against a stand-in gh that records whether the merge call ran. The cases
# check whether the merge ran, the result word and the exit status, and that
# no term reaches the output. Where a term matches they also check the two
# structured facts in the reason: the list of texts that matched and the
# number of terms. They do not check other wording.
#
# The squash message is cut from the PR description, so through the merge step
# a term in the message is always in the description too. The helper
# autodrive_merge_public_text is therefore also called directly with three
# distinct texts, to show that each text is checked on its own.
#
# No network, no real gh, no agent runtime, no waits.
set -uo pipefail
exec </dev/null

# An auto-drive run exports its gh merge guard to every bash in it; the guard
# would refuse the stand-in merge. Remove it, as test-auto-drive-to-merge.sh
# does.
unset BASH_ENV ENV AMPLIHACK_MERGE_GUARD AMPLIHACK_MERGE_GUARD_USER_BASH_ENV
unset -f gh 2>/dev/null || true
_path=""
while IFS= read -r -d: _entry; do
  case "${_entry}" in */gh-merge-guard|*/gh-merge-guard/) ;; *) _path="${_path:+${_path}:}${_entry}" ;; esac
done <<< "${PATH}:"
PATH="${_path}"; export PATH
unset _path _entry
unset AMPLIHACK_PUBLIC_TEXT_DENY_FILE AUTODRIVE_STATE_DIR AUTODRIVE_GUIDANCE_TARGET GH_HOST

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${HERE}/../../.." && pwd -P)"
MERGE_TOOL="${REPO_ROOT}/amplifier-bundle/tools/autodrive_merge.sh"

command -v jq >/dev/null 2>&1 || { echo "HARNESS-ERROR: jq is required" >&2; exit 2; }
[ -f "$MERGE_TOOL" ] || { echo "HARNESS-ERROR: missing $MERGE_TOOL" >&2; exit 2; }

PASS_COUNT=0; FAIL_COUNT=0
pass() { PASS_COUNT=$((PASS_COUNT + 1)); echo "  PASS[$1]: $2"; }
fail() { FAIL_COUNT=$((FAIL_COUNT + 1)); echo "  FAIL[$1]: $2"; }

WORK="$(mktemp -d)" || exit 2
trap 'rm -rf "$WORK"' EXIT
export TMPDIR="$WORK"
mkdir -p "$WORK/bin"

SHA="0123456789abcdef0123456789abcdef01234567"
TERM_WORD="zorblaxhost"

# The stand-in gh, modelled on FAKE_GH in
# crates/amplihack-cli/tests/issue_2575_agentic_merge_ready.rs. State is read
# from $FAKE_STATE: title, body, state. A merge call writes merge-called and
# the argv, and marks the PR merged.
cat > "$WORK/bin/gh" <<'GH'
#!/usr/bin/env bash
set -u
S="$FAKE_STATE"
if [ "${1:-}" = api ]; then
  case "${!#}" in
    repos/org/repo/pulls/7)
      printf 'HTTP/2.0 200\r\n\r\n'
      jq -cn --rawfile title "$S/title" --rawfile body "$S/body" \
        --arg state "$(cat "$S/state")" --arg head "$(cat "$S/head")" '{
          number:7, title:$title, body:$body, merged:($state == "MERGED"),
          state:(if $state == "OPEN" then "open" else "closed" end),
          mergeable_state:"clean",
          base:{repo:{full_name:"org/repo"}},
          head:{sha:$head, repo:{full_name:"org/repo"}}}'
      exit $? ;;
    repos/org/repo)
      printf 'HTTP/2.0 200\r\n\r\n'
      printf '{"allow_merge_commit":true,"allow_squash_merge":true,"allow_rebase_merge":true}\n'
      exit 0 ;;
  esac
  echo "stand-in gh: unexpected api call" >&2
  exit 1
fi
case "${1:-} ${2:-}" in
  "pr checks")
    printf 'ci\tpass\t1m\thttps://example.invalid/ci\n'
    exit 0 ;;
  "pr merge")
    : > "$S/merge-called"
    printf '%s\n' "$@" > "$S/merge-argv"
    cat > "$S/merge-body"
    printf MERGED > "$S/state"
    exit 0 ;;
esac
echo "stand-in gh: unexpected call" >&2
exit 1
GH
chmod 755 "$WORK/bin/gh"

# run_case <name> <title> <body> [deny-file-value|-unset-]
# Sets RC, RESULT, OUT (stdout and stderr) and MERGED (yes or no).
run_case() {
  local title="$2" body="$3" deny="${4--unset-}" st="$WORK/$1"
  mkdir -p "$st"
  printf '%s' "$title" > "$st/title"
  printf '%s' "$body" > "$st/body"
  printf OPEN > "$st/state"
  printf '%s' "$SHA" > "$st/head"
  OUT="$(
    export FAKE_STATE="$st" AMPLIHACK_HOME="$REPO_ROOT" GH_REPO=org/repo PATH="$WORK/bin:$PATH"
    # shellcheck disable=SC2030 # the case runs in its own subshell on purpose
    if [ "$deny" = -unset- ]; then unset AMPLIHACK_PUBLIC_TEXT_DENY_FILE
    else export AMPLIHACK_PUBLIC_TEXT_DENY_FILE="$deny"; fi
    # shellcheck source=../../tools/autodrive_merge.sh
    . "$MERGE_TOOL" || exit 90
    autodrive_merge 7 "$SHA" 2>&1
  )"
  RC=$?
  RESULT="$(printf '%s\n' "$OUT" | jq -n -R -r '[inputs | fromjson? | select(type == "object") | .result // empty] | last // empty' 2>/dev/null)"
  REASON="$(printf '%s\n' "$OUT" | jq -n -R -r '[inputs | fromjson? | select(type == "object") | .reason // empty] | last // empty' 2>/dev/null)"
  if [ -f "$st/merge-called" ]; then MERGED=yes; else MERGED=no; fi
}

# reason_facts: sets LABELS and COUNT from REASON, empty when absent.
reason_facts() {
  LABELS=""; COUNT=""
  if [[ "$REASON" =~ :\ ([0-9]+)\ of\ the\ terms\ .*\ matched\ in\ the\ (.*)\ \(of\ the\ squash ]]; then
    COUNT="${BASH_REMATCH[1]}"; LABELS="${BASH_REMATCH[2]}"
  fi
}

expect_facts() { # <id> <labels> <count>
  reason_facts
  if [ "$LABELS" = "$2" ] && [ "$COUNT" = "$3" ]; then pass "$1-facts" "the reason names exactly '$2' and the count $3"
  else fail "$1-facts" "labels='$LABELS' count='$COUNT'; want '$2' and $3"; fi
}

no_term_in_output() { # <id>
  if printf '%s' "$OUT" | grep -qwi -e "$TERM_WORD"; then
    fail "$1-no-term" "a term reached the output"
  else
    pass "$1-no-term" "no term in the output"
  fi
}

expect_merged() { # <id> <desc>
  if [ "$MERGED" = yes ] && [ "$RESULT" = merged ] && [ "$RC" -eq 0 ]; then pass "$1" "$2"
  else fail "$1" "merged=$MERGED result=$RESULT rc=$RC"; fi
  no_term_in_output "$1"
}

expect_blocked() { # <id> <desc> <result> <rc>
  if [ "$MERGED" = no ] && [ "$RESULT" = "$3" ] && [ "$RC" -eq "$4" ]; then pass "$1" "$2"
  else fail "$1" "merged=$MERGED result=$RESULT rc=$RC; want no merge, $3, $4"; fi
  no_term_in_output "$1"
}

DENY="$WORK/deny-terms"
printf 'unrelatedterm\n%s\n' "$TERM_WORD" > "$DENY"
CLEAN_TITLE="Fix the merge step"
CLEAN_BODY="The change fixes the merge step."

echo "== #3678 the merge step's public-text check =="

run_case unset "$CLEAN_TITLE" "Mentions $TERM_WORD only where no list is set."
expect_merged 3678-unset "with the input unset the merge goes ahead"

run_case empty "$CLEAN_TITLE" "Mentions $TERM_WORD only where the list is empty." ""
expect_merged 3678-empty "with the input set to the empty string the merge goes ahead"

run_case title "Fix the ZorblaxHost merge step" "$CLEAN_BODY" "$DENY"
expect_blocked 3678-title "a term in the title, in mixed case, stops the merge" message-unavailable 6

run_case message "$CLEAN_TITLE" "The change touches /srv/$TERM_WORD/data." "$DENY"
expect_blocked 3678-message "a term in the squash message stops the merge" message-unavailable 6

run_case description "$CLEAN_TITLE" "$(printf '%s\n\n<!-- merge-ready-report -->\nVerified on %s.\n' "$CLEAN_BODY" "$TERM_WORD")" "$DENY"
expect_blocked 3678-description "a term only after the merge-ready report line stops the merge" message-unavailable 6

run_case longer-word "$CLEAN_TITLE" "The ${TERM_WORD}ess pattern is not the term." "$DENY"
expect_merged 3678-longer-word "a term inside a longer word does not match"

MISSING="$WORK/no-such-deny-file"
run_case missing "$CLEAN_TITLE" "$CLEAN_BODY" "$MISSING"
expect_blocked 3678-missing "a deny file that cannot be read stops the merge" refused 4
if [[ "$REASON" == *AMPLIHACK_PUBLIC_TEXT_DENY_FILE* && "$REASON" == *"$MISSING"* ]]; then
  pass 3678-missing-names "the reason names the variable and the path"
else
  fail 3678-missing-names "the reason does not name the variable and the path"
fi

run_case directory "$CLEAN_TITLE" "$CLEAN_BODY" "$WORK"
expect_blocked 3678-directory "a deny path that is a folder stops the merge" refused 4

CRLF="$WORK/deny-crlf"
printf '\r\n  \t\r\n%s\r\n\n' "$TERM_WORD" > "$CRLF"
run_case crlf "$CLEAN_TITLE" "$CLEAN_BODY" "$CRLF"
expect_merged 3678-crlf-clean "a deny file with blank lines and CRLF endings does not match everything"
run_case crlf-hit "$CLEAN_TITLE" "Runs on $TERM_WORD." "$CRLF"
expect_blocked 3678-crlf-hit "a term from a CRLF line still matches" message-unavailable 6

EMPTY_LIST="$WORK/deny-empty"
: > "$EMPTY_LIST"
run_case empty-list "$CLEAN_TITLE" "$CLEAN_BODY" "$EMPTY_LIST"
expect_merged 3678-empty-list "a readable file with no terms lets the merge go ahead"

run_case labels-title "Fix the ZorblaxHost merge step" "$CLEAN_BODY" "$DENY"
expect_facts 3678-title "title" 1

run_case labels-both "$CLEAN_TITLE" "Runs on $TERM_WORD." "$DENY"
expect_facts 3678-body "message, description" 1

TWO="$WORK/deny-two"
printf '%s\nsecondprivword\nunusedterm\n' "$TERM_WORD" > "$TWO"
run_case two-terms "Fix secondprivword" "Runs on $TERM_WORD." "$TWO"
expect_blocked 3678-two-terms "two terms in different texts stop the merge" message-unavailable 6
expect_facts 3678-two-terms "title, message, description" 2

# Terms whose edges are not word characters (crusty round 2): an edge such as
# `/` already separates, so a word character beside it does not hide the term.
PATHS="$WORK/deny-paths"
printf '/home/%s\n' "$TERM_WORD" > "$PATHS"
run_case path-url "$CLEAN_TITLE" "See https://host/home/$TERM_WORD for logs." "$PATHS"
expect_blocked 3678-path-url "a path term after a host name stops the merge" message-unavailable 6
run_case path-word-before "$CLEAN_TITLE" "See x/home/$TERM_WORD here." "$PATHS"
expect_blocked 3678-path-word-before "a path term after a word character stops the merge" message-unavailable 6
run_case path-port "$CLEAN_TITLE" "Copied to host:22/home/$TERM_WORD/data today." "$PATHS"
expect_blocked 3678-path-port "a path term in host:port/path form stops the merge" message-unavailable 6
run_case path-longer "$CLEAN_TITLE" "See /home/${TERM_WORD}ess here." "$PATHS"
expect_merged 3678-path-longer "a path term whose word edge runs into a longer word does not match"
run_case word-glued "$CLEAN_TITLE" "See x${TERM_WORD} and ${TERM_WORD}y here." "$DENY"
expect_merged 3678-word-glued "a word term glued to word characters does not match"
run_case word-later "$CLEAN_TITLE" "See x${TERM_WORD} and then $TERM_WORD here." "$DENY"
expect_blocked 3678-word-later "a later whole occurrence matches after an earlier glued one" message-unavailable 6

# Direct calls with three distinct texts, so each text is shown to be checked
# on its own and the labels and count are exact.
direct() { # <title> <message> <description>
  REASON="$(
    # shellcheck source=../../tools/autodrive_merge_message.sh
    . "${REPO_ROOT}/amplifier-bundle/tools/autodrive_merge_message.sh" || exit 90
    AMPLIHACK_PUBLIC_TEXT_DENY_FILE="$TWO" autodrive_merge_public_text "$1" "$2" "$3"
  )"
  RC=$?
}
expect_direct() { # <id> <rc> <labels> <count>
  reason_facts
  if [ "$RC" -eq "$2" ] && [ "$LABELS" = "$3" ] && [ "$COUNT" = "$4" ]; then pass "$1" "rc $2, labels '$3', count '$4'"
  else fail "$1" "rc=$RC labels='$LABELS' count='$COUNT'; want $2, '$3', '$4'"; fi
  if printf '%s' "$REASON" | grep -qwi -e "$TERM_WORD" -e secondprivword; then fail "$1-no-term" "a term reached the reason"
  else pass "$1-no-term" "no term in the reason"; fi
}
direct "Clean title" "Mentions $TERM_WORD." "Clean description"
expect_direct 3678-direct-message 1 "message" 1
direct "Clean title" "Clean message" "Mentions SecondPrivWord."
expect_direct 3678-direct-description 1 "description" 1
direct "$TERM_WORD fix" "Clean message" "Clean description"
expect_direct 3678-direct-title 1 "title" 1
direct "$TERM_WORD" "secondprivword" "$TERM_WORD and secondprivword"
expect_direct 3678-direct-all 1 "title, message, description" 2
direct "Clean title" "Clean message" "Clean description"
expect_direct 3678-direct-clean 0 "" ""

# When the matcher itself fails, the check refuses (status 2) and the reason
# names the variable but not the readable deny file's path.
REASON="$(
  # shellcheck source=../../tools/autodrive_merge_message.sh
  . "${REPO_ROOT}/amplifier-bundle/tools/autodrive_merge_message.sh" || exit 90
  awk() { return 1; }  # a matcher that fails
  AMPLIHACK_PUBLIC_TEXT_DENY_FILE="$TWO" autodrive_merge_public_text "Clean title" "Clean message" "Clean description"
)"
RC=$?
if [ "$RC" -eq 2 ] && [[ "$REASON" == *AMPLIHACK_PUBLIC_TEXT_DENY_FILE* && "$REASON" != *"$TWO"* ]]; then
  pass 3678-matcher-failed "a failed matcher refuses without naming the deny file's path"
else
  fail 3678-matcher-failed "rc=$RC; want 2, the variable named and the path absent"
fi

echo
echo "#3678 public-text check: ${PASS_COUNT} passed, ${FAIL_COUNT} failed"
[ "$FAIL_COUNT" -eq 0 ]
