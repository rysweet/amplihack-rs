#!/usr/bin/env bash
# Issue #3994 (a) and (d): outside-in acceptance test of the built binaries.
#
# Each case runs one real `amplihack profile rotate watch` process against a
# temporary HOME, a fake `claude`, an empty stand-in process table
# (AMPLIHACK_TEST_PROC_ROOT) and a loopback stand-in for the usage and
# profile endpoints (`socat`, bound to 127.0.0.1 only). No real login, no
# network, no real profile root.
#
# A step stopped by a weekly limit message that names no model, on the plan
# login `live`, while it ran on Fable, writes a block that states the model
# (the unit tests in tests_issue_3994_cycle.rs drive the step's own writer).
# This script puts that block in the ledger as the step writes it, with the
# watch stopped, and starts the watch again. The live login then reads a
# low session and a week at 55%, so the reading ends the block.
#
#   A. The block states Fable. The reading leaves a record of a limit on
#      Fable for `live` in its place, with the block's end, logs one line
#      naming the login and the model, and the same cycle moves to `other`,
#      which has Fable room, passing over `spare`, whose Fable week is full.
#   T. The twin: the block states no model. The reading ends it, no record
#      is left, and the watch stays.
#   U. As A, with `--models Opus`: the record is left, but Fable is not
#      counted by this host, so the watch stays.
#   S. A block that states no model stands on `live`, and beside it the
#      record a second step on Fable kept (`block_model::on_stand`, or the
#      busy-rotator hand-off): stated, with the block's own `at` and end.
#      The reading ends the block as it would with no record, the Fable
#      record stays, and the same cycle moves to `other`.
#   D. Part (d). The real `amplihack-hooks limit-resume` runs under a
#      stand-in `claude -p` on `~/.claude` after a session limit stop on the
#      live login. The transcript ends, as current clients write it, in
#      three untimed lines after the timed error line. The hook reads the
#      stop time from the timed line, hands the stop to the real
#      `amplihack profile note-limit`, and the rotate log holds the record
#      line; the watch moves and the hook exits 2.
#   E. The twin of D: the transcript has only untimed lines. The hook hands
#      nothing on and its resume log line names `no-stop-time`.
#
# Needs socat and jq (Linux). Runs locally and is not part of CI.
# Cases D and E need AMPLIHACK_QA_HOOKS_BINARY.
#
# Usage: AMPLIHACK_QA_BINARY=target/debug/amplihack \
#        AMPLIHACK_QA_HOOKS_BINARY=target/debug/amplihack-hooks \
#        bash tests/qa/issue-3994-model-record.sh
set -euo pipefail

fail() { echo "FAIL: $*" >&2; exit 1; }
FAILED=0
CASE_FAILED=0
soft() { echo "FAIL: $*"; FAILED=1; CASE_FAILED=1; }
pass() { [[ $CASE_FAILED -eq 1 ]] || echo "PASS: $*"; CASE_FAILED=0; }

abs() { echo "$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"; }
[[ -n "${AMPLIHACK_QA_BINARY:-}" && -x "${AMPLIHACK_QA_BINARY:-}" ]] \
  || fail "AMPLIHACK_QA_BINARY must name an executable candidate amplihack binary"
command -v socat >/dev/null 2>&1 || fail "socat is required for the stand-in endpoints"
command -v jq >/dev/null 2>&1 || fail "jq is required to write the step's block"
BIN="$(abs "$AMPLIHACK_QA_BINARY")"
HOOKS=""
if [[ -n "${AMPLIHACK_QA_HOOKS_BINARY:-}" ]]; then
  [[ -x "$AMPLIHACK_QA_HOOKS_BINARY" ]] \
    || fail "AMPLIHACK_QA_HOOKS_BINARY must name an executable candidate amplihack-hooks binary"
  HOOKS="$(abs "$AMPLIHACK_QA_HOOKS_BINARY")"
fi
INTERVAL="${QA_WATCH_INTERVAL:-10}"
# Seconds after a cycle line for the cycle to finish its decision.
SETTLE="${QA_SETTLE_SECS:-4}"

SOCAT_PID=""
DRAIN_PID=""
WATCH_PID=""
HOOK_PID=""
WORK=""
# The stand-in session and the hook it runs, by their own process ids.
kill_hook() {
  [[ -n "$HOOK_PID" ]] || return 0
  local kids
  kids="$(cat "/proc/$HOOK_PID/task/$HOOK_PID/children" 2>/dev/null || true)"
  # shellcheck disable=SC2086
  kill $kids "$HOOK_PID" 2>/dev/null || true
}
cleanup() {
  kill_hook
  [[ -z "$WATCH_PID" ]] || kill "$WATCH_PID" 2>/dev/null || true
  [[ -z "$DRAIN_PID" ]] || kill "$DRAIN_PID" 2>/dev/null || true
  [[ -z "$SOCAT_PID" ]] || kill "$SOCAT_PID" 2>/dev/null || true
  wait 2>/dev/null || true
  if [[ -z "${QA_KEEP:-}" && -n "$WORK" && "$WORK" == "${TMPDIR:-/tmp}"/model-record-qa.* && -d "$WORK" ]]; then
    rm -rf -- "$WORK"
  fi
}
trap cleanup EXIT
WORK="$(mktemp -d "${TMPDIR:-/tmp}/model-record-qa.XXXXXX")"
[[ "$WORK" =~ ^[A-Za-z0-9._/-]+$ ]] || fail "unsuitable scratch folder name: $WORK"

FX="$WORK/fx"
QA_BIN_DIR="$WORK/bin"
mkdir -p "$FX/usage" "$FX/profile" "$QA_BIN_DIR" "$WORK/tmp"
chmod 700 "$WORK/tmp"

cat > "$QA_BIN_DIR/claude" <<CLAUDE
#!/usr/bin/env bash
if [[ "\${1:-}" == "--version" ]]; then echo "2.1.319 (Claude Code)"; exit 0; fi
printf '%s\n' "\$*" >> "$WORK/claude-calls"
exit 1
CLAUDE
chmod +x "$QA_BIN_DIR/claude"

# --- The stand-in endpoints ------------------------------------------------------
# GET /api/oauth/usage and /api/oauth/profile answer for a bearer token
# `qa-<name>` from $FX/usage/<name>.json and $FX/profile/<name>.json. Each
# usage request is logged to $FX/reads as `<name> <session> <week>`.
cat > "$WORK/handler.sh" <<'HANDLER'
#!/usr/bin/env bash
set -u
FIX="${QA_FIXTURE:?}"
reply() { # status text, body
  printf 'HTTP/1.1 %s\r\nContent-Type: application/json\r\nContent-Length: %d\r\nConnection: close\r\n\r\n%s' \
    "$1" "${#2}" "$2"
}
IFS= read -r -t 10 -n 2048 request || exit 0
request=${request%$'\r'}
auth=""
count=0
while IFS= read -r -t 10 -n 4096 header; do
  header=${header%$'\r'}
  [[ -n "$header" ]] || break
  lower=$(printf '%s' "${header%%:*}" | tr '[:upper:]' '[:lower:]')
  [[ "$lower" != authorization ]] || auth=${header#*: }
  count=$((count + 1))
  [[ $count -lt 64 ]] || exit 0
done
read -r method path _ <<< "$request"
path=${path%%\?*}
token=${auth#Bearer }
if [[ ! "$token" =~ ^qa-([a-z0-9][a-z0-9-]{0,63})$ ]]; then
  reply "401 Unauthorized" '{"error":"unauthorized"}'; exit 0
fi
name=${BASH_REMATCH[1]}
[[ "$method" == "GET" ]] || { reply "405 Method Not Allowed" '{}'; exit 0; }
case "$path" in
  /api/oauth/usage)
    [[ -f "$FIX/usage/$name.json" ]] || { reply "404 Not Found" '{}'; exit 0; }
    body="$(cat "$FIX/usage/$name.json")"
    printf '%s %s\n' "$name" "$(cat "$FIX/usage/$name.fig" 2>/dev/null)" >> "$FIX/reads"
    reply "200 OK" "$body" ;;
  /api/oauth/profile)
    [[ -f "$FIX/profile/$name.json" ]] || { reply "404 Not Found" '{}'; exit 0; }
    reply "200 OK" "$(cat "$FIX/profile/$name.json")" ;;
  *) reply "404 Not Found" '{}' ;;
esac
HANDLER
chmod +x "$WORK/handler.sh"

mkfifo "$WORK/socat.fifo"
QA_FIXTURE="$FX" socat -d -d -T 15 \
  "TCP-LISTEN:0,bind=127.0.0.1,reuseaddr,fork,max-children=16,range=127.0.0.1/32" \
  "EXEC:bash $WORK/handler.sh" 2> "$WORK/socat.fifo" &
SOCAT_PID=$!
exec 3< "$WORK/socat.fifo"
PORT=""
while IFS= read -r -u 3 line; do
  if [[ "$line" =~ listening\ on\ AF=2\ 127\.0\.0\.1:([0-9]+) ]]; then
    PORT=${BASH_REMATCH[1]}
    break
  fi
done
[[ -n "$PORT" ]] || fail "the stand-in listener never reported a port"
cat <&3 >> "$WORK/socat.log" &
DRAIN_PID=$!
exec 3<&-
echo "stand-in listening on 127.0.0.1:<port>"

# --- The fleet ---------------------------------------------------------------------
LIVE=live
RESET_SESSION="$(date -u -d '+3 hours' +%Y-%m-%dT%H:00:00+00:00)"
RESET_WEEK="$(date -u -d '+3 days' +%Y-%m-%dT09:00:00+00:00)"
write_usage() { # name session week [fable-week]
  local scoped="[]"
  [[ -z "${4:-}" ]] || scoped="$(printf '[{"display_name":"Fable","utilization":%s,"resets_at":"%s"}]' "$4" "$RESET_WEEK")"
  printf '{"five_hour":{"utilization":%s,"resets_at":"%s"},"seven_day":{"utilization":%s,"resets_at":"%s"},"model_scoped":%s}' \
    "$2" "$RESET_SESSION" "$3" "$RESET_WEEK" "$scoped" > "$FX/usage/$1.json.tmp"
  printf 's=%s w=%s fable=%s' "$2" "$3" "${4:--}" > "$FX/usage/$1.fig"
  mv "$FX/usage/$1.json.tmp" "$FX/usage/$1.json"
}
write_profile() { # name
  printf '{"account":{"uuid":"u-%s","email":"%s@example.invalid"},"organization":{"uuid":"org-a"}}' \
    "$1" "$1" > "$FX/profile/$1.json"
}
write_login() { # directory name
  mkdir -p "$1"
  printf '{"claudeAiOauth":{"accessToken":"qa-%s","expiresAt":4102444800000,"refreshToken":"rt-%s"}}' \
    "$2" "$2" > "$1/.credentials.json"
  chmod 600 "$1/.credentials.json"
  printf '{"oauthAccount":{"accountUuid":"u-%s","emailAddress":"%s@example.invalid","organizationUuid":"org-a"}}' \
    "$2" "$2" > "$1/.claude.json"
  chmod 600 "$1/.claude.json"
}

PROCT=""
new_table() { # case name: an empty stand-in process table
  PROCT="$WORK/tmp/proc.$1"
  rm -rf -- "$PROCT"
  mkdir -p "$PROCT/self"
  chmod 700 "$PROCT"
  printf 'HOME=/stand-in\0' > "$PROCT/self/environ"
}

QA_HOME=""
ROOT=""
cli_env() { # the environment every amplihack run gets
  echo HOME="$QA_HOME" PATH="$QA_BIN_DIR:/usr/bin:/bin" TERM=dumb TMPDIR="$WORK/tmp" \
    AMPLIHACK_SKIP_AUTO_INSTALL=1 AMPLIHACK_TEST_HOME_GUARD=1 \
    AMPLIHACK_TEST_PROC_ROOT="$PROCT" \
    AMPLIHACK_PROFILE_USAGE_API_BASE="http://127.0.0.1:$PORT" \
    AMPLIHACK_PROFILE_USAGE_TOKEN_URL="http://127.0.0.1:$PORT/oauth/token" \
    AMPLIHACK_PROFILE_USAGE_PROBE=direct
}
run_cli() { # args; stdout to $WORK/stdout, stderr to $WORK/stderr, status in $STATUS
  set +e
  # shellcheck disable=SC2046
  (cd "$WORK" && env -i $(cli_env) "$BIN" "$@") > "$WORK/stdout" 2> "$WORK/stderr"
  STATUS=$?
  set -e
}
live_token() { tr -d ' \n' < "$QA_HOME/.claude/.credentials.json" | sed -n 's/.*"accessToken":"\([^"]*\)".*/\1/p'; }

new_home() { # case name, then the logins: a fresh HOME, each stored, `live` in ~/.claude
  local name=$1 who
  shift
  new_table "$name"
  QA_HOME="$WORK/home.$name"
  ROOT="$QA_HOME/.amplihack/claude-profiles"
  rm -rf -- "$QA_HOME"
  mkdir -p "$QA_HOME/.claude"
  chmod 700 "$QA_HOME" "$QA_HOME/.claude"
  write_login "$QA_HOME/.claude" start
  mv "$QA_HOME/.claude/.claude.json" "$QA_HOME/.claude.json"
  for who in "$@" start; do write_profile "$who"; done
  for who in "$@"; do
    run_cli profile add "$who"
    [[ $STATUS -eq 0 ]] || { cat "$WORK/stderr" >&2; fail "profile add $who"; }
    write_login "$ROOT/$who" "$who"
  done
  for who in "$@"; do
    run_cli profile seed-record "$who" --write
    [[ $STATUS -eq 0 ]] || { cat "$WORK/stderr" >&2; fail "profile seed-record $who"; }
  done
  run_cli profile switch "$LIVE"
  [[ $STATUS -eq 0 ]] || { cat "$WORK/stderr" >&2; fail "profile switch $LIVE"; }
  run_cli profile switch --none
  [[ $STATUS -eq 0 ]] || { cat "$WORK/stderr" >&2; fail "profile switch --none"; }
  run_cli profile remove default-original --yes
  [[ $STATUS -eq 0 ]] || { cat "$WORK/stderr" >&2; fail "profile remove default-original"; }
  [[ "$(live_token)" == "qa-$LIVE" ]] || fail "the setup left ~/.claude holding '$(live_token)', not qa-$LIVE"
  mkdir -p "$ROOT/.auto-switch.d"
  chmod 700 "$ROOT/.auto-switch.d"
  : > "$FX/reads"
  mark_log
}

LOG_MARK=0
mark_log() {
  local file="$ROOT/.auto-switch.d/rotate/rotate.log"
  LOG_MARK=0
  [[ ! -f "$file" ]] || LOG_MARK=$(wc -l < "$file")
}
rotate_log() {
  local file="$ROOT/.auto-switch.d/rotate/rotate.log"
  [[ -f "$file" ]] || return 0
  tail -n "+$((LOG_MARK + 1))" "$file"
}
cycle_lines() { local n; n=$(rotate_log | grep -c " cycle live=" || true); echo "${n:-0}"; }
swapped() { rotate_log | grep -q " swap $LIVE->"; }

watch_start() { # extra rotate flags
  # No subshell: `env` replaces itself with the binary, so $! is the watch itself.
  # shellcheck disable=SC2046
  env -C "$WORK" -i $(cli_env) "$BIN" profile rotate watch --interval "$INTERVAL" "$@" \
    > "$WORK/stdout" 2> "$WORK/stderr" &
  WATCH_PID=$!
  echo "  $ amplihack profile rotate watch --interval $INTERVAL $*   (pid <watch>)"
}
watch_stop() {
  [[ -z "$WATCH_PID" ]] || { kill "$WATCH_PID" 2>/dev/null || true; wait "$WATCH_PID" 2>/dev/null || true; }
  WATCH_PID=""
}
# Waits until the rotate log has more than $1 cycle lines, at most $2 seconds.
cycle_wait() { # count seconds
  local end=$((SECONDS + $2))
  while (( SECONDS < end )); do
    [[ "$(cycle_lines)" -gt "$1" ]] && return 0
    kill -0 "$WATCH_PID" 2>/dev/null || return 1
    sleep 0.3
  done
  return 1
}
LEDGER() { echo "$ROOT/.auto-switch.d/rotate/ledger.json"; }
show() {
  sed 's/^/  | /' <<< "$(rotate_log | grep -v 'sessions archive')"
}
# The block a step on Fable writes for a weekly stop naming no model, ten
# minutes ago, stating a reset three days on (step_block::note_model_block).
# `model` is empty for the twin, whose block states none.
BLOCK_AT=0
BLOCK_UNTIL=0
put_block() { # model
  BLOCK_AT=$(( $(date +%s) - 600 ))
  BLOCK_UNTIL=$(( $(date +%s) + 3 * 86400 ))
  local tmp; tmp="$(LEDGER).qa"
  jq --arg m "$1" --argjson at "$BLOCK_AT" --argjson until "$BLOCK_UNTIL" \
    '.overflow_blocked = ((.overflow_blocked // {}) + {"live": ({at: $at, until: $until, reason: "spend_limit", kind: "week_limit"} + (if $m == "" then {} else {model: $m} end))})' \
    "$(LEDGER)" > "$tmp"
  chmod 600 "$tmp"
  mv "$tmp" "$(LEDGER)"
  echo "  step block on live: $(jq -c '.overflow_blocked.live | {reason, kind, model, until_minus_at: (.until - .at)}' "$(LEDGER)")"
}

# The record a second step on Fable keeps beside a standing block that
# states no model: stated, with the block's own `at` and end.
put_record() { # model
  local tmp; tmp="$(LEDGER).qa"
  jq --arg m "$1" --argjson at "$BLOCK_AT" --argjson until "$BLOCK_UNTIL" \
    '.model_limits = ((.model_limits // {}) + {"live": {($m): {at: $at, until: $until, stated: true}}})' \
    "$(LEDGER)" > "$tmp"
  chmod 600 "$tmp"
  mv "$tmp" "$(LEDGER)"
  echo "  step record on live: $(jq -c '.model_limits.live' "$(LEDGER)")"
}

# One case: the watch's first cycle stays on `live` with room; the watch is
# stopped, the step's block written, and the watch started again for one
# more cycle on the reading that ends it.
run_case() { # name model flags...; RECORD_MODEL adds a stated record beside the block
  local name=$1 model=$2
  shift 2
  new_home "$name" live spare other
  write_usage live 10 55
  write_usage spare 20 40 100
  write_usage other 20 60 40
  watch_start "$@"
  cycle_wait 0 $((INTERVAL * 3 + 30)) || soft "case $name: no first cycle line"
  sleep "$SETTLE"
  watch_stop
  swapped && soft "case $name: the watch moved before the step's block"
  [[ -f "$(LEDGER)" ]] || fail "case $name: the watch left no ledger"
  put_block "$model"
  [[ -z "${RECORD_MODEL:-}" ]] || put_record "$RECORD_MODEL"
  mark_log
  watch_start "$@"
  cycle_wait 0 $((INTERVAL * 3 + 30)) || soft "case $name: no cycle line after the block"
  sleep "$SETTLE"
  watch_stop
  LOG="$(rotate_log)"
  show
  RECORD="$(jq -c '.model_limits.live // {}' "$(LEDGER)")"
  STANDING="$(jq -c --argjson now "$(date +%s)" '.overflow_blocked.live // null | select(. != null and .until > $now)' "$(LEDGER)")"
  echo "  ledger: model_limits.live=$RECORD standing block on live: ${STANDING:-none}"
}

want() { [[ -z "${QA_ONLY:-}" || "$QA_ONLY" == *"$1"* ]]; }

# --- Case A: the block states Fable ------------------------------------------
if want A; then
run_case model-a Fable
until_rec="$(jq -r '.Fable.until // empty' <<< "$RECORD")"
[[ "$until_rec" == "$BLOCK_UNTIL" ]] || soft "case A: the Fable record ends at '${until_rec}', not the block's end $BLOCK_UNTIL"
[[ "$(jq -r '.Fable.at // empty' <<< "$RECORD")" == "$BLOCK_AT" ]] || soft "case A: the record's at is not the block's"
[[ "$(jq -r '.Fable.stated' <<< "$RECORD")" == true ]] || soft "case A: the record is not stated"
[[ -z "$STANDING" ]] || soft "case A: the block still stands"
[[ "$(grep -c "step block on plan login live ended with room in both windows; the step ran on Fable" <<< "$LOG" || true)" -eq 1 ]] \
  || soft "case A: not one line naming live and Fable"
grep -q " swap live->other " <<< "$LOG" || soft "case A: no swap live->other"
! grep -q " swap live->spare " <<< "$LOG" || soft "case A: the move went to spare, whose Fable week is full"
[[ "$(live_token)" == "qa-other" ]] || soft "case A: ~/.claude holds $(live_token)"
pass "case A: the reading ended the block, left a Fable record with the block's end, and the same cycle moved live->other"
fi

# --- Case T: the twin, with no model -----------------------------------------
if want T; then
run_case model-t ""
[[ "$RECORD" == "{}" ]] || soft "case T: a record was left: $RECORD"
[[ -z "$STANDING" ]] || soft "case T: the block still stands"
! grep -q "the step ran on" <<< "$LOG" || soft "case T: a model line was written"
! grep -Eq " swap live->" <<< "$LOG" || soft "case T: the watch moved"
[[ "$(live_token)" == "qa-live" ]] || soft "case T: ~/.claude holds $(live_token)"
pass "case T: the block with no model ended with no record left, and the watch stayed"
fi

# --- Case U: Fable is not one of this host's models --------------------------
if want U; then
run_case model-u Fable --models Opus
[[ "$(jq -r '.Fable.until // empty' <<< "$RECORD")" == "$BLOCK_UNTIL" ]] || soft "case U: no Fable record with the block's end"
! grep -Eq " swap live->" <<< "$LOG" || soft "case U: the watch moved for a model it does not count"
[[ "$(live_token)" == "qa-live" ]] || soft "case U: ~/.claude holds $(live_token)"
pass "case U: with --models Opus the Fable record was left and the watch stayed"
fi

# --- Case S: a block with no model, and a step's Fable record beside it ---
if want S; then
RECORD_MODEL=Fable run_case model-s ""
[[ -z "$STANDING" ]] || soft "case S: the block with no model still stands: $STANDING"
[[ "$(jq -r '.Fable.until // empty' <<< "$RECORD")" == "$BLOCK_UNTIL" ]] || soft "case S: the Fable record did not stay with its end"
grep -q "unblock: step block on plan login live ended; a later reading shows both windows below 100%" <<< "$LOG" || soft "case S: no line for the ended block"
grep -q " swap live->other " <<< "$LOG" || soft "case S: no swap live->other"
! grep -q " swap live->spare " <<< "$LOG" || soft "case S: the move went to spare, whose Fable week is full"
[[ "$(live_token)" == "qa-other" ]] || soft "case S: ~/.claude holds $(live_token)"
pass "case S: the reading ended the block with no model, the step's Fable record stayed, and the same cycle moved live->other"
fi

# --- Cases D and E: a print-mode stop whose transcript ends in untimed lines --
# A stand-in `claude -p` runs the real hook on a session limit stop on the
# live login. `lines` is the transcript the session leaves: in D the timed
# error line and then three untimed closing lines, in E the untimed lines
# alone. The hook's stdout, stderr and exit status are printed.
HOOK_STATUS=0
print_mode_stop() { # case name, with-timed-line (yes|no)
  local name=$1 timed=$2 transcript started end
  transcript="$WORK/transcript.$name.jsonl"
  : > "$transcript"
  if [[ "$timed" == yes ]]; then
    printf '{"type":"user","timestamp":"%s"}\n' "$(date -u -d '-40 seconds' +%Y-%m-%dT%H:%M:%S.000Z)" >> "$transcript"
    printf '{"type":"assistant","timestamp":"%s","isApiErrorMessage":true}\n' "$(date -u -d '-2 seconds' +%Y-%m-%dT%H:%M:%S.000Z)" >> "$transcript"
  fi
  printf '{"type":"last-prompt","sessionId":"qa-3994-%s"}\n' "$name" >> "$transcript"
  printf '{"type":"api-request-route","sessionId":"qa-3994-%s"}\n' "$name" >> "$transcript"
  printf '{"type":"cost-state","sessionId":"qa-3994-%s"}\n' "$name" >> "$transcript"
  chmod 600 "$transcript"
  echo "  transcript, last lines by type:"
  sed -E 's/^\{"type":"([a-z-]+)"(,"timestamp":"[^"]*")?.*/    \1\2/' "$transcript"
  STOP_TEXT="You've hit your session limit · resets $(date -u -d '+3 hours' '+%-I%P') (UTC)"
  printf '{"hook_event_name":"StopFailure","session_id":"qa-3994-%s","transcript_path":"%s","error":"rate_limit","error_details":"429","last_assistant_message":"%s"}' \
    "$name" "$transcript" "$STOP_TEXT" > "$WORK/payload.$name.json"
  started=$SECONDS
  # shellcheck disable=SC2046
  env -C "$WORK" -i $(cli_env | sed 's/AMPLIHACK_TEST_PROC_ROOT=[^ ]*//') \
    HOOK="$HOOKS" AMPLIHACK_CLAUDE_PROFILE_ROOT="$ROOT" AMPLIHACK_CLAUDE_AUTO_SWITCH=1 \
    AMPLIHACK_AMPLIHACK_BINARY_PATH="$BIN" \
    bash -c 'exec -a claude /bin/sh -c "\"\$HOOK\" limit-resume < \"\$1\"; exit \$?" claude "$0" -p step-prompt' \
    "$WORK/payload.$name.json" > "$WORK/hook.$name.out" 2> "$WORK/hook.$name.err" &
  HOOK_PID=$!
  echo "  $ claude -p step-prompt   (stand-in; runs amplihack-hooks limit-resume, pid <hook>)"
  # A driver bound, not a judgement: the hook ends on its own.
  end=$((SECONDS + INTERVAL * 4 + 60))
  while (( SECONDS < end )) && kill -0 "$HOOK_PID" 2>/dev/null; do sleep 0.3; done
  kill -0 "$HOOK_PID" 2>/dev/null && { soft "case $name: the hook was still running at the driver bound"; kill_hook; }
  HOOK_STATUS=0
  wait "$HOOK_PID" || HOOK_STATUS=$?
  HOOK_PID=""
  echo "  the hook exited $HOOK_STATUS, $((SECONDS - started)) s after it started"
  sed 's/^/  stderr: /' "$WORK/hook.$name.err"
}
resume_log() { local f="$ROOT/.auto-switch.d/resume/resume.log"; [[ ! -f "$f" ]] || cat "$f"; }

if want D || want E; then
  [[ -n "$HOOKS" ]] || fail "cases D and E need AMPLIHACK_QA_HOOKS_BINARY"
fi

if want D; then
new_home untimed-d live spare
write_usage live 30 40
write_usage spare 0 20
watch_start
# Two cycles, so the stop comes well after the setup's own switch record:
# a stop within a second of a swap is one on the outgoing login.
cycle_wait 1 $((INTERVAL * 3 + 30)) || soft "case D: no second cycle"
sleep "$SETTLE"
swapped && soft "case D: the watch moved before the stop"
# The stop comes just after a cycle, and from then on the live login reads
# a full session, as it does after a real session limit. A reading after
# the stop that still showed room would end the block by the plan-login
# rule, and whether one landed first would depend on timing.
cycle_wait "$(cycle_lines)" $((INTERVAL * 2 + 30)) || soft "case D: no cycle before the stop"
write_usage live 100 40
print_mode_stop D yes
sleep "$SETTLE"
watch_stop
LOG="$(rotate_log)"
show
sed 's/^/  resume.log: /' <<< "$(resume_log)"
echo "  ledger: overflow_blocked.live=$(jq -c '.overflow_blocked.live // null | if . == null then null else {reason, kind, until_minus_at: (.until - .at)} end' "$(LEDGER)")"
[[ "$(jq -r ".overflow_blocked.live.kind // empty" "$(LEDGER)")" == session_limit ]] || soft "case D: the ledger holds no session-limit block on live"
grep -q "ALERT: login $LIVE hit its session limit; blocked until " <<< "$LOG" || soft "case D: the rotate log holds no record line for the stop"
grep -q " swap $LIVE->spare " <<< "$LOG" || soft "case D: no swap $LIVE->spare"
[[ $HOOK_STATUS -eq 2 ]] || soft "case D: the hook exited $HOOK_STATUS, not 2"
! grep -q "no-stop-time" <<< "$(resume_log)" || soft "case D: the hook found no stop time"
pass "case D: the stop time came from the timed line before three untimed lines, the stop was recorded and the watch moved"
fi

if want E; then
new_home untimed-e live spare
write_usage live 30 40
write_usage spare 0 20
watch_start
cycle_wait 1 $((INTERVAL * 3 + 30)) || soft "case E: no second cycle"
sleep "$SETTLE"
print_mode_stop E no
sleep "$SETTLE"
watch_stop
LOG="$(rotate_log)"
show
sed 's/^/  resume.log: /' <<< "$(resume_log)"
grep -q "detail=no-stop-time" <<< "$(resume_log)" || soft "case E: the resume log does not name no-stop-time"
! grep -q " swap $LIVE->" <<< "$LOG" || soft "case E: the watch moved"
pass "case E: with no timed line the stop was not handed on, and the hook named no-stop-time"
fi

[[ $FAILED -eq 0 ]] || fail "one or more cases failed"
echo "MODEL_RECORD_QA_PASSED"
