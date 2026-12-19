#!/usr/bin/env bash
# Issue #3987: outside-in acceptance test of the built binary.
#
# Each case runs against a temporary HOME, a fake `claude`, a stand-in
# process table (AMPLIHACK_TEST_PROC_ROOT) and a loopback stand-in for the
# usage and profile endpoints (`socat`, bound to 127.0.0.1 only). No real
# login, no network, no real profile root. `live` starts in ~/.claude,
# `spare` is a plan login with its week spent, and `reserve` is the credit
# fallback (`--credit-fallback reserve`), not marked overflow.
#
#   A. A real `rotate watch`. Cycle 1 reads the live login with room (its
#      Fable week at 90 per cent) and stays. Then the step's stop text is
#      handed to the real `amplihack profile note-limit live` (the limit
#      note), and the live login's next read answers HTTP 429. The watch
#      moves onto the fallback in that cycle, and the line names the reason.
#      Then `spare`'s spent week resets, it reads with room, and the watch
#      leaves the fallback for it. (A good read at the model week limit
#      takes the fallback on main already, in that cycle, so the path where
#      only the last good reading shows the limit is left to the unit test
#      `a_429_after_a_full_model_week_reading_takes_the_fallback`.)
#   B. As A, with a real process named `claude` holding the fallback's folder
#      as its configuration folder for the whole case. Then the limit note and
#      the 429. The watch writes the
#      default pointer and its record naming the fallback and moves no login
#      file. The holder still reads its own login. A launch resolved after
#      the pointer is written runs from the fallback's folder. Then `spare`'s
#      spent week resets and it reads with room: the watch clears the pointer
#      and its record. The live read still answers 429, and by #3879 a 429
#      read never moves the host, so whether the watch also swaps to `spare`
#      is printed, not judged.
#   C. No limit record. A process named `claude` holds the fallback's folder.
#      Cycle 1 reads the live login with its Fable week at 100%, so the watch
#      points new launches at the fallback, and the stored reading (the one
#      the cycle line shows as `last`) keeps that week. Then the live read
#      answers HTTP 429: the pointer stays across the failed read. Then the
#      holder ends, and the watch moves onto the fallback with a line that
#      names the reading.
#
# The stand-in process table holds only this process's own `self` entry and,
# in B, a link to the holder's real `/proc` entry, so the host's own
# processes play no part.
#
# Needs socat (Linux). Runs locally and is not part of CI.
#
# Usage: AMPLIHACK_QA_BINARY=target/debug/amplihack \
#        bash tests/qa/issue-3987-credit-fallback-429.sh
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
HOLDER_PID=""
WORK=""
holder_stop() {
  [[ -z "$HOLDER_PID" ]] || { kill "$HOLDER_PID" 2>/dev/null || true; wait "$HOLDER_PID" 2>/dev/null || true; }
  HOLDER_PID=""
}
cleanup() {
  holder_stop
  [[ -z "$WATCH_PID" ]] || kill "$WATCH_PID" 2>/dev/null || true
  [[ -z "$DRAIN_PID" ]] || kill "$DRAIN_PID" 2>/dev/null || true
  [[ -z "$SOCAT_PID" ]] || kill "$SOCAT_PID" 2>/dev/null || true
  wait 2>/dev/null || true
  if [[ -z "${QA_KEEP:-}" && -n "$WORK" && "$WORK" == "${TMPDIR:-/tmp}"/credit-fallback-429-qa.* && -d "$WORK" ]]; then
    rm -rf -- "$WORK"
  fi
}
trap cleanup EXIT
WORK="$(mktemp -d "${TMPDIR:-/tmp}/credit-fallback-429-qa.XXXXXX")"
[[ "$WORK" =~ ^[A-Za-z0-9._/-]+$ ]] || fail "unsuitable scratch folder name: $WORK"

FX="$WORK/fx"
QA_BIN_DIR="$WORK/bin"
HOLD_DIR="$WORK/holder"
mkdir -p "$FX/usage" "$FX/profile" "$FX/status" "$QA_BIN_DIR" "$HOLD_DIR" "$WORK/tmp"
chmod 700 "$WORK/tmp"

# The fake `claude` a launch runs: it records the folder it was given.
cat > "$QA_BIN_DIR/claude" <<CLAUDE
#!/usr/bin/env bash
if [[ "\${1:-}" == "--version" ]]; then echo "2.1.319 (Claude Code)"; exit 0; fi
printf '%s\n' "\${CLAUDE_CONFIG_DIR:-<unset>}" >> "$WORK/launch-config"
exit 0
CLAUDE
chmod +x "$QA_BIN_DIR/claude"

# The session holder: a process named `claude` that reads its own login's
# token once a second, for as long as it runs.
# A direct interpreter line, so the process's name is the script's: claude.
cat > "$HOLD_DIR/claude" <<'HOLDER'
#!/bin/bash
while :; do
  tok="$(sed -n 's/.*"accessToken":"\([^"]*\)".*/\1/p' "$CLAUDE_CONFIG_DIR/.credentials.json" 2>/dev/null || true)"
  printf '%s %s\n' "$(date +%s)" "${tok:-<none>}" >> "$HOLD_LOG"
  read -r -t 1 _ <> "$HOLD_FIFO" || true
done
HOLDER
chmod +x "$HOLD_DIR/claude"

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
# Inode and digest of a login file.
stamp() { printf '%s %s' "$(stat -c %i "$1")" "$(sha256sum < "$1" | cut -c1-16)"; }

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

# Starts the holder on `$ROOT/<name>` and links its real /proc entry, and
# nothing else of the host's table, into the stand-in table.
holder_start() { # name
  HOLD_LOG="$WORK/holder.log"
  : > "$HOLD_LOG"
  rm -f "$WORK/holder.fifo"
  mkfifo "$WORK/holder.fifo"
  env -i PATH=/usr/bin:/bin HOME="$QA_HOME" CLAUDE_CONFIG_DIR="$ROOT/$1" \
    HOLD_LOG="$HOLD_LOG" HOLD_FIFO="$WORK/holder.fifo" "$HOLD_DIR/claude" &
  HOLDER_PID=$!
  local end=$((SECONDS + 10))
  while (( SECONDS < end )) && [[ "$(cat "/proc/$HOLDER_PID/comm" 2>/dev/null)" != claude ]]; do sleep 0.1; done
  [[ "$(cat "/proc/$HOLDER_PID/comm" 2>/dev/null)" == claude ]] || fail "the holder did not start as claude"
  ln -s "/proc/$HOLDER_PID" "$PROCT/$HOLDER_PID"
  echo "  holder: a process named claude with CLAUDE_CONFIG_DIR=<root>/$1   (pid <holder>)"
}
# The holder is running and read its login's token in the last 3 seconds.
holder_reads() { # token
  local last
  kill -0 "$HOLDER_PID" 2>/dev/null || return 1
  sleep 2
  last="$(tail -n 1 "$HOLD_LOG")"
  [[ "${last#* }" == "$1" ]] && (( $(date +%s) - ${last%% *} <= 3 ))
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
# A week for `spare` that is spent and resets in about 70 seconds, so the
# watch reads `spare` again once it has reset.
spare_spent_briefly() { write_usage spare 0 100 "" "$(date -u -d '+70 seconds' +%Y-%m-%dT%H:%M:%S+00:00)"; }

# A launch resolved now: the folder the fake claude was given.
launch_now() {
  rm -f "$WORK/launch-config"
  set +e
  # shellcheck disable=SC2046
  (cd "$WORK" && timeout 120 env -i $(cli_env) \
    AMPLIHACK_CLAUDE_BINARY_PATH="$QA_BIN_DIR/claude" AMPLIHACK_ROTATE_AUTOSTART=0 \
    AMPLIHACK_GOVERNOR=off AMPLIHACK_NONINTERACTIVE=1 AMPLIHACK_NO_FRESHNESS_CHECK=1 \
    AMPLIHACK_SKIP_POWER_STEERING=1 AMPLIHACK_SKIP_REFLECTION=1 \
    "$BIN" claude --subprocess-safe -- -p step) > "$WORK/launch.stdout" 2> "$WORK/launch.stderr" < /dev/null
  LAUNCH_STATUS=$?
  set -e
  LAUNCHED="$(tail -n 1 "$WORK/launch-config" 2>/dev/null || echo '<none>')"
  echo "  $ amplihack claude --subprocess-safe -- -p step   (exit $LAUNCH_STATUS; CLAUDE_CONFIG_DIR=${LAUNCHED/#$ROOT/<root>})"
}
pointer() { cat "$ROOT/.default" 2>/dev/null || echo "<none>"; }
show() {
  sed 's/^/  | /' <<< "$(rotate_log | grep -v 'sessions archive')"
  echo "  usage reads served:"
  sed 's/^/  > /' "$FX/reads"
}

# QA_ONLY=<letters> runs only those cases, for diagnosis.
want() { [[ -z "${QA_ONLY:-}" || "$QA_ONLY" == *"$1"* ]]; }

# --- Case A: the 429 cycle takes the fallback; a plan login with room ends it ---
if want A; then
new_home fallback-429 live spare reserve
write_usage "$LIVE" 10 40 90
spare_spent_briefly
write_usage reserve 0 100
watch_start --credit-fallback reserve
cycle_wait 0 || soft "case A: no first cycle"
before_429="$(rotate_log)"
note_fable_limit
answer_429 "$LIVE"
line_wait " swap $LIVE->reserve " || soft "case A: no swap onto the fallback after the 429"
took="$(rotate_log)"
write_usage spare 0 20
line_wait " swap reserve->spare " 180 || soft "case A: the watch did not leave the fallback for spare"
watch_stop
log="$(rotate_log)"
show
grep -q "^$LIVE s=10 w=40 fable=90" "$FX/reads" || soft "case A: the live login's first reading was not served"
grep -q "^$LIVE 429 " "$FX/reads" || soft "case A: no 429 was served for the live login"
! grep -q " swap $LIVE->" <<< "$before_429" || soft "case A: a swap before the 429"
grep -Eq "note: login $LIVE hit its Fable limit" <<< "$log" || soft "case A: no Fable limit note"
taken="$(grep "moving onto credit fallback reserve" <<< "$took" | tail -n 1)"
[[ -n "$taken" ]] || soft "case A: no taken line"
grep -q "read failed" <<< "$taken" || soft "case A: the taken line gives no reason: $taken"
! grep -q "the live login's room is unknown" <<< "$took" || soft "case A: the unknown-room line was written"
grep -q " swap $LIVE->reserve .*reason=credit-fallback" <<< "$took" || soft "case A: the swap onto reserve has no credit-fallback reason"
[[ "$(live_token)" == "qa-spare" ]] || soft "case A: ~/.claude holds $(live_token), not qa-spare"
echo "  taken line: ${taken#* }"
pass "case A: after the 429 the watch took the fallback in that cycle, and left it for spare once spare had room"
fi

# --- Case B: a session on the fallback's folder gets the pointer ---------------
if want B; then
new_home pointer-429 live spare reserve
write_usage "$LIVE" 10 40 90
spare_spent_briefly
write_usage reserve 0 100
holder_start reserve
reserve_before="$(stamp "$ROOT/reserve/.credentials.json")"
live_before="$(stamp "$QA_HOME/.claude/.credentials.json")"
watch_start --credit-fallback reserve
cycle_wait 0 || soft "case B: no first cycle"
before_429="$(rotate_log)"
note_fable_limit
answer_429 "$LIVE"
line_wait "new launches use credit login reserve" || soft "case B: no credit-pointer line after the 429"
pointed="$(pointer)"
run_cli profile rotate status
status_line="$(grep -i "credit pointer" "$WORK/stdout" || true)"
reserve_after="$(stamp "$ROOT/reserve/.credentials.json")"
live_after="$(stamp "$QA_HOME/.claude/.credentials.json")"
holder_reads qa-reserve && holder_ok=yes || holder_ok=no
launch_now
launched_b="$LAUNCHED"
write_usage spare 0 20
line_wait "cycle live=$LIVE .* spare:s=0%,w=20%" 180 || soft "case B: no cycle read spare with room"
pointer_end="$(pointer)"
run_cli profile rotate status
status_end="$(grep -i "credit pointer" "$WORK/stdout" || true)"
holder_reads qa-reserve && holder_end=yes || holder_end=no
launch_now
launched_end="$LAUNCHED"
reserve_end="$(stamp "$ROOT/reserve/.credentials.json")"
watch_stop
holder_stop
log="$(rotate_log)"
show
echo "  pointer after the 429: $pointed; status: ${status_line:-<no credit pointer line>}"
echo "  reserve login file before/after: $reserve_before / $reserve_after"
echo "  ~/.claude login file before/after: $live_before / $live_after"
echo "  holder read qa-reserve after the pointer: $holder_ok; after spare had room: $holder_end"
echo "  pointer after spare had room: $pointer_end; status: ${status_end:-<no credit pointer line>}"
echo "  launch after spare had room: CLAUDE_CONFIG_DIR=${launched_end/#$ROOT/<root>}"
if grep -q " swap $LIVE->spare " <<< "$(rotate_log)"; then
  echo "  observed: the watch swapped $LIVE->spare"
else
  echo "  observed: the watch stayed on $LIVE, whose read answers 429, and made no swap"
fi
grep -q "^$LIVE 429 " "$FX/reads" || soft "case B: no 429 was served for the live login"
! grep -Eq " swap [a-z0-9-]+->" <<< "$before_429" || soft "case B: a swap before the 429"
[[ "$pointed" == reserve ]] || soft "case B: the pointer is $pointed, not reserve"
grep -q "reserve" <<< "$status_line" || soft "case B: rotate status names no credit pointer to reserve"
[[ "$reserve_before" == "$reserve_after" ]] || soft "case B: the fallback's login file changed"
[[ "$live_before" == "$live_after" ]] || soft "case B: the live login file changed"
! grep -q " swap $LIVE->reserve " <<< "$log" || soft "case B: the watch moved the fallback's login"
[[ $holder_ok == yes ]] || soft "case B: the holder did not read its login after the pointer"
[[ "$launched_b" == "$ROOT/reserve" ]] || soft "case B: the launch ran from ${launched_b/#$ROOT/<root>}, not <root>/reserve"
[[ "$pointer_end" != reserve ]] || soft "case B: the pointer still names reserve after spare had room"
[[ -z "$status_end" || "$status_end" != *reserve* ]] || soft "case B: the record still names reserve after spare had room"
[[ "$launched_end" != "$ROOT/reserve" ]] || soft "case B: a launch after spare had room still ran from <root>/reserve"
[[ "$reserve_before" == "$reserve_end" ]] || soft "case B: the fallback's login file changed by the end"
[[ $holder_end == yes ]] || soft "case B: the holder did not read its login at the end"
[[ "$(live_token)" != "qa-reserve" ]] || soft "case B: ~/.claude holds qa-reserve"
pass "case B: with a session on the fallback's folder the watch pointed launches at it, moved no login, and ended the pointer when spare had room"
fi

# --- Case C: no limit record; a good read at the Fable week limit, then a 429 ---
if want C; then
new_home full-read-429 live spare reserve
write_usage "$LIVE" 10 40 100
write_usage spare 0 100
write_usage reserve 0 100
holder_start reserve
watch_start --credit-fallback reserve
line_wait "new launches use credit login reserve" || soft "case C: no credit-pointer line after the full read"
pointed_full="$(pointer)"
# The stored reading the cycle line shows as `last`: the live login's Fable
# week at 100% must be in it before the next read fails.
stored_fable="$(tr -d ' \n' < "$ROOT/.auto-switch.d/usage.json" 2>/dev/null \
  | grep -o '"label":"Fable","used_percentage":100[.0]*,"resets_at":[0-9]*' | head -n 1 || true)"
reads_before="$(grep -c "^$LIVE 429 " "$FX/reads" || true)"
answer_429 "$LIVE"
n_before="$(cycle_lines)"
cycle_wait "$n_before" || soft "case C: no cycle after the 429"
cycle_wait "$((n_before + 1))" || soft "case C: no second cycle after the 429"
pointed_429="$(pointer)"
after_429="$(rotate_log)"
holder_stop
line_wait " swap $LIVE->reserve " || soft "case C: no swap onto the fallback once its folder had no session"
watch_stop
log="$(rotate_log)"
show
taken="$(grep "moving onto credit fallback reserve" <<< "$log" | tail -n 1 || true)"
echo "  pointer after the full read: $pointed_full; after the 429: $pointed_429"
echo "  stored Fable week of the live login: ${stored_fable:-<none>}"
echo "  taken line: ${taken#* }"
[[ "${reads_before:-0}" -eq 0 ]] || soft "case C: a 429 was served before the full read"
grep -q "^$LIVE s=10 w=40 fable=100" "$FX/reads" || soft "case C: the full reading was not served"
grep -q "^$LIVE 429 " "$FX/reads" || soft "case C: no 429 was served for the live login"
! grep -q "hit its Fable limit" <<< "$log" || soft "case C: a limit record was written"
[[ -n "$stored_fable" ]] || soft "case C: the stored reading holds no Fable week at 100%"
[[ "$pointed_full" == reserve ]] || soft "case C: the full read did not point launches at reserve"
[[ "$pointed_429" == reserve ]] || soft "case C: the pointer did not last across the failed read"
! grep -q "the live login's room is unknown" <<< "$after_429" || soft "case C: the unknown-room line was written"
grep -q "Fable week full" <<< "$taken" || soft "case C: the taken line does not name the reading: $taken"
[[ "$(live_token)" == "qa-reserve" ]] || soft "case C: ~/.claude holds $(live_token), not qa-reserve"
pass "case C: with no limit record the full reading kept the pointer across the 429, and the move onto the fallback named it"
fi

[[ $FAILED -eq 0 ]] || fail "one or more cases failed"
echo "CREDIT_FALLBACK_429_QA_PASSED"
