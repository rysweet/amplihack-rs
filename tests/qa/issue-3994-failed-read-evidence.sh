#!/usr/bin/env bash
# Issue #3994, part (b): outside-in acceptance test of the built binary.
#
# Each case runs against a temporary HOME, a fake `claude`, a stand-in
# process table (AMPLIHACK_TEST_PROC_ROOT) and a loopback stand-in for the
# usage and profile endpoints (`socat`, bound to 127.0.0.1 only). No real
# login, no network, no real profile root. `live` starts in ~/.claude,
# `spare` is a plan login with room (its Fable week at 10 per cent) and
# `reserve` a plan login with its week spent. No credit fallback is set.
#
#   A. A real `rotate watch`. Cycle 1 reads the live login with room and
#      stays. Then the live login's reads answer HTTP 429, with no record and
#      a last reading below 100%: the watch stays with the 429 line, as
#      before. Then the step's stop text is handed to the real
#      `amplihack profile note-limit live`, which records the live login's
#      Fable limit. The live read still answers 429, and the watch moves to
#      `spare` in that cycle. The swap line names the record.
#   B. As A with no limit note: every cycle after the 429 stays with the
#      429 line, and nothing moves.
#
# Needs socat (Linux). Runs locally and is not part of CI.
#
# Usage: AMPLIHACK_QA_BINARY=target/debug/amplihack \
#        bash tests/qa/issue-3994-failed-read-evidence.sh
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
BIN="$(abs "$AMPLIHACK_QA_BINARY")"
INTERVAL="${QA_WATCH_INTERVAL:-10}"
# Seconds after a cycle line for the cycle to finish its decision.
SETTLE="${QA_SETTLE_SECS:-4}"

SOCAT_PID=""
DRAIN_PID=""
WATCH_PID=""
WORK=""
cleanup() {
  [[ -z "$WATCH_PID" ]] || kill "$WATCH_PID" 2>/dev/null || true
  [[ -z "$DRAIN_PID" ]] || kill "$DRAIN_PID" 2>/dev/null || true
  [[ -z "$SOCAT_PID" ]] || kill "$SOCAT_PID" 2>/dev/null || true
  wait 2>/dev/null || true
  if [[ -z "${QA_KEEP:-}" && -n "$WORK" && "$WORK" == "${TMPDIR:-/tmp}"/failed-read-evidence-qa.* && -d "$WORK" ]]; then
    rm -rf -- "$WORK"
  fi
}
trap cleanup EXIT
WORK="$(mktemp -d "${TMPDIR:-/tmp}/failed-read-evidence-qa.XXXXXX")"
[[ "$WORK" =~ ^[A-Za-z0-9._/-]+$ ]] || fail "unsuitable scratch folder name: $WORK"

FX="$WORK/fx"
QA_BIN_DIR="$WORK/bin"
mkdir -p "$FX/usage" "$FX/profile" "$FX/status" "$QA_BIN_DIR" "$WORK/tmp"
chmod 700 "$WORK/tmp"

# The fake `claude` a launch runs: it records the folder it was given.
cat > "$QA_BIN_DIR/claude" <<CLAUDE
#!/usr/bin/env bash
if [[ "\${1:-}" == "--version" ]]; then echo "2.1.319 (Claude Code)"; exit 0; fi
printf '%s\n' "\${CLAUDE_CONFIG_DIR:-<unset>}" >> "$WORK/launch-config"
exit 0
CLAUDE
chmod +x "$QA_BIN_DIR/claude"

# --- The stand-in endpoints ------------------------------------------------------
# GET /api/oauth/usage and /api/oauth/profile answer for a bearer token
# `qa-<name>` from $FX/usage/<name>.json and $FX/profile/<name>.json. A file
# $FX/status/<name> makes the usage read answer that status line instead.
# Each usage request is logged to $FX/reads as `<name> <figures or status>`.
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
    if [[ -f "$FIX/status/$name" ]]; then
      printf '%s %s\n' "$name" "$(cat "$FIX/status/$name")" >> "$FIX/reads"
      reply "$(cat "$FIX/status/$name")" '{"error":{"type":"rate_limit_error"}}'; exit 0
    fi
    [[ -f "$FIX/usage/$name.json" ]] || { printf '%s 404\n' "$name" >> "$FIX/reads"; reply "404 Not Found" '{}'; exit 0; }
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
RESET_WEEK="$(date -u -d '+4 days' +%Y-%m-%dT09:00:00+00:00)"
RESET_FABLE="$(date -u -d '+3 days' +%Y-%m-%dT09:00:00+00:00)"
write_usage() { # name session week [fable [week reset]]
  local models="" week_reset="${5:-$RESET_WEEK}"
  [[ -z "${4:-}" ]] || models="$(printf ',"model_scoped":[{"display_name":"Fable","utilization":%s,"resets_at":"%s"}]' "$4" "$RESET_FABLE")"
  printf '{"five_hour":{"utilization":%s,"resets_at":"%s"},"seven_day":{"utilization":%s,"resets_at":"%s"}%s}' \
    "$2" "$RESET_SESSION" "$3" "$week_reset" "$models" > "$FX/usage/$1.json.tmp"
  printf 's=%s w=%s fable=%s' "$2" "$3" "${4:--}" > "$FX/usage/$1.fig"
  mv "$FX/usage/$1.json.tmp" "$FX/usage/$1.json"
  rm -f "$FX/status/$1"
}
answer_429() { printf '429 Too Many Requests' > "$FX/status/$1"; }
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
new_table() { # case name: a stand-in process table with only `self`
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
token_in() { tr -d ' \n' < "$1/.credentials.json" | sed -n 's/.*"accessToken":"\([^"]*\)".*/\1/p'; }
live_token() { token_in "$QA_HOME/.claude"; }

new_home() { # case name, then the logins: a fresh HOME, each stored, `live` in ~/.claude
  local name=$1 who
  shift
  new_table "$name"
  QA_HOME="$WORK/home.$name"
  ROOT="$QA_HOME/.amplihack/claude-profiles"
  rm -rf -- "$QA_HOME"
  rm -f "$FX"/usage/* "$FX"/status/* "$WORK/launch-config"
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
}

rotate_log() {
  local file="$ROOT/.auto-switch.d/rotate/rotate.log"
  [[ -f "$file" ]] || return 0
  cat "$file"
}
cycle_lines() { local n; n=$(rotate_log | grep -c " cycle live=" || true); echo "${n:-0}"; }

watch_start() { # extra rotate flags
  # No subshell: `env` replaces itself with the binary, so $! is the watch itself.
  # shellcheck disable=SC2046
  env -C "$WORK" -i $(cli_env) "$BIN" profile rotate watch --interval "$INTERVAL" "$@" \
    > "$WORK/watch.stdout" 2> "$WORK/watch.stderr" &
  WATCH_PID=$!
  echo "  $ amplihack profile rotate watch --interval $INTERVAL $*   (pid <watch>)"
}
watch_stop() {
  [[ -z "$WATCH_PID" ]] || { kill "$WATCH_PID" 2>/dev/null || true; wait "$WATCH_PID" 2>/dev/null || true; }
  WATCH_PID=""
}
# Waits until the rotate log has more than $1 cycle lines, then lets the
# cycle settle.
cycle_wait() { # count
  local end=$((SECONDS + INTERVAL * 3 + 30))
  while (( SECONDS < end )); do
    if [[ "$(cycle_lines)" -gt "$1" ]]; then sleep "$SETTLE"; return 0; fi
    kill -0 "$WATCH_PID" 2>/dev/null || return 1
    sleep 0.3
  done
  return 1
}
# Waits for a line matching the pattern in the rotate log, by default for
# at most 3 cycles.
line_wait() { # pattern [seconds]
  local end=$((SECONDS + ${2:-$((INTERVAL * 3 + 30))}))
  while (( SECONDS < end )); do
    rotate_log | grep -Eq "$1" && { sleep "$SETTLE"; return 0; }
    sleep 0.3
  done
  return 1
}
# The step's stop text, handed to the real note-limit command.
note_fable_limit() {
  local text
  text="You've hit your Fable limit · resets $(date -u -d '+3 days' '+%b %-d, %-I%P') (UTC)"
  set +e
  # shellcheck disable=SC2046
  printf '%s\n' "$text" | (cd "$WORK" && env -i $(cli_env) "$BIN" profile note-limit "$LIVE") \
    > "$WORK/note.stdout" 2> "$WORK/note.stderr"
  NOTE_STATUS=$?
  set -e
  echo "  $ amplihack profile note-limit $LIVE < stop text   (exit $NOTE_STATUS)"
}
show() {
  sed 's/^/  | /' <<< "$(rotate_log | grep -v 'sessions archive')"
  echo "  usage reads served:"
  sed 's/^/  > /' "$FX/reads"
}

# QA_ONLY=<letters> runs only those cases, for diagnosis.
want() { [[ -z "${QA_ONLY:-}" || "$QA_ONLY" == *"$1"* ]]; }
STAY_429="stay: live read answered HTTP 429, not counted as a failed probe"

# --- Case A: a 429 stays; with the limit record the 429 cycle moves ------------
if want A; then
new_home record-429 live spare reserve
write_usage "$LIVE" 10 40 60
write_usage spare 0 20 10
write_usage reserve 0 100
watch_start
cycle_wait 0 || soft "case A: no first cycle"
answer_429 "$LIVE"
line_wait "$STAY_429" || soft "case A: no 429 stay line before the record"
before_note="$(rotate_log)"
note_fable_limit
line_wait " swap $LIVE->spare " || soft "case A: no swap to spare after the record"
watch_stop
log="$(rotate_log)"
show
swap="$(grep " swap $LIVE->spare " <<< "$log" | tail -n 1 || true)"
stay="$(grep -F "$STAY_429" <<< "$before_note" | tail -n 1 || true)"
grep -q "^$LIVE s=10 w=40 fable=60" "$FX/reads" || soft "case A: the live login's first reading was not served"
grep -q "^$LIVE 429 " "$FX/reads" || soft "case A: no 429 was served for the live login"
! grep -q " swap " <<< "$before_note" || soft "case A: a swap before the record"
[[ $NOTE_STATUS -eq 0 ]] || soft "case A: note-limit exited $NOTE_STATUS"
grep -Eq "note: login $LIVE hit its Fable limit" <<< "$log" || soft "case A: no Fable limit note"
grep -q "the live login's read failed and it hit its Fable limit until " <<< "$swap" \
  || soft "case A: the swap line does not name the record: $swap"
[[ "$(live_token)" == "qa-spare" ]] || soft "case A: ~/.claude holds $(live_token), not qa-spare"
echo "  429 stay line: ${stay#* }"
echo "  swap line: ${swap#* }"
pass "case A: with no evidence the 429 stayed; with the Fable record the 429 cycle moved to spare and named the record"
fi

# --- Case B: no record and no full reading: the 429 stays ----------------------
if want B; then
new_home plain-429 live spare reserve
write_usage "$LIVE" 10 40 60
write_usage spare 0 20 10
write_usage reserve 0 100
watch_start
cycle_wait 0 || soft "case B: no first cycle"
answer_429 "$LIVE"
n_before="$(cycle_lines)"
cycle_wait "$n_before" || soft "case B: no cycle after the 429"
cycle_wait "$((n_before + 1))" || soft "case B: no second cycle after the 429"
watch_stop
log="$(rotate_log)"
show
grep -q "^$LIVE 429 " "$FX/reads" || soft "case B: no 429 was served for the live login"
[[ "$(grep -cF "$STAY_429" <<< "$log")" -ge 2 ]] || soft "case B: fewer than two 429 stay lines"
! grep -q " swap " <<< "$log" || soft "case B: a swap with no evidence"
! grep -q "hit its Fable limit" <<< "$log" || soft "case B: a limit record was written"
[[ "$(live_token)" == "qa-$LIVE" ]] || soft "case B: ~/.claude holds $(live_token), not qa-$LIVE"
echo "  429 stay line: $(grep -F "$STAY_429" <<< "$log" | tail -n 1 | cut -d' ' -f2-)"
pass "case B: with no record and no full reading every 429 cycle stayed"
fi

[[ $FAILED -eq 0 ]] || fail "one or more cases failed"
echo "FAILED_READ_EVIDENCE_QA_PASSED"
