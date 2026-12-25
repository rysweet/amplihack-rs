# shellcheck shell=bash
# autodrive_refusal.sh — is a child's failure a terminal policy refusal?
#
# Sourced by autodrive_goal_loop.sh (and the autodrive_escalate.sh alias) and by
# workflow_hook_repair.sh from their own directory, never executed. It
# defines functions only: no top-level commands, no shell-option changes.
#
# Issue #1437: the loop used to grep a child's transcript for the guard's
# refusal text. A transcript holds every file the round's agents read and every
# refusal a descendant already handled inline, so an agent whose API session
# died after it had pushed its work was reported as refused, and the run
# stopped for good. Two things decide now, and transcript text is neither:
#
#   1. the child's exit status, compared as the string 79 (#1327/#1332);
#   2. "structural_refusal": true on the LAST line of the log that begins with
#      the runner's marker prefix `amplihack.recipe.failure_class `. The runner
#      writes its marker after all step output, so a nested run's marker or a
#      forged one printed earlier is overridden by the outermost runner's.
#
# Every marker value is cleaned before use (SR-5), so a hostile log cannot add
# a history row, write escape sequences to stderr or break the escalation JSON.
# Fields are read with the same `orch helper` the loop uses for every
# structured verdict; this file adds no dependency.
#
#   classify_child <log>               prints the last marker line; sets the
#                                      cleaned CHILD_FAILURE_* and
#                                      CHILD_STRUCTURAL_REFUSAL. Always 0.
#   terminal_refusal <rc> <log>        0 when terminal, 1 otherwise (always 1
#                                      for rc 0 or a non-integer rc); prints
#                                      nothing; sets TERMINAL_WHY.
#   child_failure_summary <rc> <log>   prints `rc=<n> class=<c> retryable=<r>`
#                                      plus ` signal=<s>` when there is one.
#   log_body <log>                     the log without input echoes.
#   usage_limit_failure <rc> <log>     0 when a non-zero exit carries a
#                                      column-0 failure_class marker whose
#                                      top-level class is usage_limit (#1801).
#
# log_body and usage_limit_failure moved here from autodrive_escalate.sh
# (#3129), which now sources this file so its callers keep them.
#
# Docs: docs/reference/auto-drive-to-merge.md#autodrive_refusalsh

# autodrive_marker_field <json> <name> [extract-field options]: one field, or nothing.
autodrive_marker_field() {
  local json="${1:-}" field="$2"
  shift 2
  printf '%s' "$json" \
    | "${AMPLIHACK_BIN:-amplihack}" orch helper extract-json --require-field "$field" 2>/dev/null \
    | "${AMPLIHACK_BIN:-amplihack}" orch helper extract-field --field "$field" --default "" "$@" 2>/dev/null
  return 0
}

classify_child() { # classify_child <log>
  CHILD_FAILURE_CLASS="unknown"; CHILD_FAILURE_RETRYABLE="unknown"
  CHILD_FAILURE_SIGNAL=""; CHILD_STRUCTURAL_REFUSAL=""
  local log="${1:-}" line json value
  [ -n "$log" ] && [ -f "$log" ] && [ -r "$log" ] || return 0
  # The prefix is FAILURE_CLASS_MARKER_PREFIX in
  # crates/amplihack-cli/src/commands/recipe/run/failure_class.rs. Anchored at
  # the start of the line with the dots escaped, so an indented or quoted copy
  # of a marker is not one. -a reads a log with binary bytes in it; only the
  # last line is kept, and the log is never read into a variable.
  line="$(LC_ALL=C grep -a '^amplihack\.recipe\.failure_class ' "$log" 2>/dev/null | tail -n 1)"
  [ -n "$line" ] || return 0
  printf '%s\n' "$line"
  json="${line#amplihack.recipe.failure_class }"

  # Preserve trailing newlines too; command substitution normally strips them.
  value="$(autodrive_marker_field "$json" class; printf '.')"
  value="${value%.}"
  value="${value%$'\n'}" # remove exactly the extract-field output terminator
  # Validate the entire value: grep -x accepts any matching line in a
  # multiline value, which would let a class inject another history row.
  case "$value" in
    ''|*[!abcdefghijklmnopqrstuvwxyz_]*) ;;
    *) [ "${#value}" -le 32 ] && CHILD_FAILURE_CLASS="$value" ;;
  esac
  value="$(autodrive_marker_field "$json" retryable --require-boolean)"
  case "$value" in true|false) CHILD_FAILURE_RETRYABLE="$value" ;; esac
  # Check the JSON type before rendering: the string "true" is not a refusal.
  value="$(autodrive_marker_field "$json" structural_refusal --require-boolean)"
  case "$value" in true|false) CHILD_STRUCTURAL_REFUSAL="$value" ;; esac
  value="$(autodrive_marker_field "$json" signal | LC_ALL=C tr -d '\000-\037\177' | head -c 120)"
  [ "$value" = "null" ] || CHILD_FAILURE_SIGNAL="$value"
  return 0
}

# shellcheck disable=SC2034 # TERMINAL_WHY is read by the caller.
terminal_refusal() { # terminal_refusal <rc> <log>
  TERMINAL_WHY=""
  if [ "${1:-}" = "79" ]; then
    TERMINAL_WHY="exit 79"
    return 0
  fi
  # A child that exited 0 was not refused. The runner writes its final marker
  # only when a run fails, so a successful child's last marker line is a nested
  # run's or a forged one. A missing or non-numeric status never reads it.
  case "${1:-}" in ''|0|*[!0-9]*) return 1 ;; esac
  classify_child "${2:-}" >/dev/null
  if [ "$CHILD_STRUCTURAL_REFUSAL" = "true" ]; then
    TERMINAL_WHY="structural_refusal in failure_class marker"
    return 0
  fi
  return 1
}

child_failure_summary() { # child_failure_summary <rc> <log>
  local rc="unknown"
  case "${1:-}" in ''|*[!0-9]*) ;; *) rc="$1" ;; esac
  classify_child "${2:-}" >/dev/null
  printf 'rc=%s class=%s retryable=%s%s\n' "$rc" "$CHILD_FAILURE_CLASS" "$CHILD_FAILURE_RETRYABLE" \
    "${CHILD_FAILURE_SIGNAL:+ signal=${CHILD_FAILURE_SIGNAL}}"
}

# log_body <log_file>: the log without input echoes, as terminal_refusal reads
# it. workflow_hook_repair.sh sources this file and uses it too.
log_body() {
  awk 'NR > 1 { if (prev ~ /^Recipe: / && $0 ~ /^(Run ID|Status): /) { cut = 1; exit } print prev } { prev = $0 } END { if (NR > 0 && !cut) print prev }' "$1" 2>/dev/null \
    | grep -vE '^[[:space:]]*(\[[0-9]{2}:[0-9]{2}:[0-9]{2}\] \[amplihack:|amplihack\.recipe\.log_pointer \{)'
}

# usage_limit_failure <rc> <log>: a non-zero exit and a column-0 failure_class
# marker in log_body whose top-level class is usage_limit (#1801). jq when
# installed, else anchored to the runner's alphabetical key order, so a class
# nested in evidence cannot match.
usage_limit_failure() {
  local m=""
  [ "${1:-0}" != "0" ] && [ -f "${2:-}" ] || return 1
  m="$(log_body "$2" | grep -E '^amplihack\.recipe\.failure_class \{')"
  [ -n "$m" ] || return 1
  if command -v jq >/dev/null 2>&1; then
    m="$(printf '%s\n' "$m" | jq -R -r 'ltrimstr("amplihack.recipe.failure_class ") | (fromjson? // null) | select(type == "object" and .class == "usage_limit") | .class' 2>/dev/null)"
  else
    m="$(printf '%s\n' "$m" | grep -E '^amplihack\.recipe\.failure_class \{"action":"[a-z_]+","attempt":[0-9]+,"class":"usage_limit"')"
  fi
  [ -n "$m" ]
}
