#!/usr/bin/env bash
# Issue #3977: outside-in acceptance test of the built binaries.
#
# Each case runs one real `amplihack profile rotate watch` process against a
# temporary HOME, a fake `claude`, an empty stand-in process table
# (AMPLIHACK_TEST_PROC_ROOT) and a loopback stand-in for the usage and
# profile endpoints (`socat`, bound to 127.0.0.1 only). No real login, no
# network, no real profile root. The driver replays the issue's readings:
# it serves the live login's next reading after each cycle line.
#
#   A. Part 1. The live login reads s 6, 13, 21, 31, 43 and w 93, 94, 96,
#      97, 99, one reading a cycle, with `--week-at 98`. The watch moves
#      with `reason=projected` before the reading of 99 per cent, after
#      which the live login answered HTTP 429.
#   B. Part 2. The live week rises 2 points a cycle to 100 per cent. The
#      one plan target is at s=0 w=98: it is passed over, and no move is made
#      up to the cycle that reads 100 per cent. What one more cycle on the
#      same reading does is printed, not judged: with a flat reading the
#      measured rate falls, and the target may then count as lasting.
#   C. Part 3. The live login reads the sequence of case A. The plan target
#      is at s=0 w=98 and `reserve`, a plan login with its week spent, is the
#      credit fallback. The watch moves onto the fallback when no plan login
#      can last, while the live login's reading still shows room.
#   D. Part 4. The real `amplihack-hooks limit-resume` runs under a stand-in
#      `claude -p` on `~/.claude` after a spend-limit 429 on the live login.
#      It hands the stop to the real `amplihack profile note-limit`, waits,
#      and exits 2 with the resume message only after the watch's move.
#
# Needs socat (Linux). Runs locally and is not part of CI.
#
# Usage: AMPLIHACK_QA_BINARY=target/debug/amplihack \
#        AMPLIHACK_QA_HOOKS_BINARY=target/debug/amplihack-hooks \
#        bash tests/qa/issue-3977-move-before-limit.sh
set -euo pipefail

fail() { echo "FAIL: $*" >&2; exit 1; }
FAILED=0
CASE_FAILED=0
soft() { echo "FAIL: $*"; FAILED=1; CASE_FAILED=1; }
pass() { [[ $CASE_FAILED -eq 1 ]] || echo "PASS: $*"; CASE_FAILED=0; }

abs() { echo "$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"; }
[[ -n "${AMPLIHACK_QA_BINARY:-}" && -x "${AMPLIHACK_QA_BINARY:-}" ]] \
  || fail "AMPLIHACK_QA_BINARY must name an executable candidate amplihack binary"
[[ -n "${AMPLIHACK_QA_HOOKS_BINARY:-}" && -x "${AMPLIHACK_QA_HOOKS_BINARY:-}" ]] \
  || fail "AMPLIHACK_QA_HOOKS_BINARY must name an executable candidate amplihack-hooks binary"
command -v socat >/dev/null 2>&1 || fail "socat is required for the stand-in endpoints"
BIN="$(abs "$AMPLIHACK_QA_BINARY")"
HOOKS="$(abs "$AMPLIHACK_QA_HOOKS_BINARY")"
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
  if [[ -z "${QA_KEEP:-}" && -n "$WORK" && "$WORK" == "${TMPDIR:-/tmp}"/move-before-limit-qa.* && -d "$WORK" ]]; then
    rm -rf -- "$WORK"
  fi
}
trap cleanup EXIT
WORK="$(mktemp -d "${TMPDIR:-/tmp}/move-before-limit-qa.XXXXXX")"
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
write_usage() { # name session week
  printf '{"five_hour":{"utilization":%s,"resets_at":"%s"},"seven_day":{"utilization":%s,"resets_at":"%s"}}' \
    "$2" "$RESET_SESSION" "$3" "$RESET_WEEK" > "$FX/usage/$1.json.tmp"
  printf 's=%s w=%s' "$2" "$3" > "$FX/usage/$1.fig"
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
# Serves the live readings one a cycle until a swap. Sets SERVED to the
# number of readings served and MOVED to the index of the reading the swap
# followed, or -1.
replay() { # "s w" ...
  local i=0 seen
  SERVED=0
  MOVED=-1
  for fig in "$@"; do
    # shellcheck disable=SC2086
    write_usage "$LIVE" $fig
    SERVED=$((i + 1))
    if [[ $i -eq 0 ]]; then
      watch_start "${FLAGS[@]}"
    fi
    seen=$i
    cycle_wait "$seen" $((INTERVAL * 3 + 30)) || { soft "no cycle line for reading $SERVED"; return; }
    sleep "$SETTLE"
    if swapped; then MOVED=$i; return; fi
    i=$((i + 1))
  done
  # One more cycle on the last reading, past the replayed sequence. A move
  # there is MOVED = the number of readings.
  cycle_wait "$i" $((INTERVAL * 3 + 30)) || true
  sleep "$SETTLE"
  if swapped; then MOVED=$i; fi
}
show() {
  sed 's/^/  | /' <<< "$(rotate_log | grep -v 'sessions archive')"
  echo "  live readings served: $(grep -c "^$LIVE " "$FX/reads" || true) requests; the last: $(cat "$FX/usage/$LIVE.fig")"
}

F=("6 93" "13 94" "21 96" "31 97" "43 99")

# QA_ONLY=<letters> runs only those cases, for diagnosis.
want() { [[ -z "${QA_ONLY:-}" || "$QA_ONLY" == *"$1"* ]]; }

# --- Case A: the move is made before the reading the 429 followed -------------
if want A; then
new_home move-early live spare
write_usage spare 0 80
FLAGS=(--week-at 98)
replay "${F[@]}"
watch_stop
log="$(rotate_log)"
show
[[ $MOVED -ge 0 ]] || soft "case A: no move"
[[ $MOVED -lt 4 ]] || soft "case A: the move followed the reading of 99 per cent"
grep -Eq " swap $LIVE->spare .*reason=projected" <<< "$log" || soft "case A: no swap $LIVE->spare with reason=projected"
! grep -q "^$LIVE s=43 w=99" "$FX/reads" || soft "case A: the reading of 99 per cent was served to the watch"
[[ "$(live_token)" == "qa-spare" ]] || soft "case A: ~/.claude holds $(live_token)"
pass "case A: the watch moved $LIVE->spare with reason=projected on reading $((MOVED + 1)) of 5, before the reading of 99 per cent"
fi

# --- Case B: a target at 98 per cent that cannot last is passed over -----------
if want B; then
new_home pass-over live spare
write_usage spare 0 98
FLAGS=(--week-at 100)
replay "10 94" "12 96" "14 98" "15 100"
watch_stop
log="$(rotate_log)"
show
# The sequence ends at the cycle that reads 100 per cent. Its lines run to
# the next cycle line; no swap may be among them.
through_100="$(awk -v live="$LIVE" 'index($0, " cycle live=" live " " live ":s=15%,w=100%") { if (seen) exit; seen = 1 } { print }' <<< "$log")"
[[ $MOVED -eq -1 || $MOVED -eq 4 ]] || soft "case B: the watch moved on reading $((MOVED + 1)) of 4"
! grep -Eq " swap [a-z0-9-]+->" <<< "$through_100" || soft "case B: a swap line up to the cycle that read 100 per cent"
if [[ $MOVED -eq 4 ]]; then
  echo "  observed past the sequence: the next cycle, on the same reading of 100 per cent, moved to spare"
else
  echo "  observed past the sequence: the next cycle, on the same reading of 100 per cent, made no move"
fi
grep -q " cycle live=$LIVE $LIVE:s=15%,w=100%" <<< "$log" || soft "case B: no cycle read the live login at 100 per cent"
grep -q "spare:s=0%,w=98%" <<< "$log" || soft "case B: spare at 98 per cent is not on a cycle line"
pass "case B: the target at s=0 w=98 was passed over in every cycle up to the live login's 100 per cent"
fi

# --- Case C: the credit fallback is taken when no plan login can last ----------
if want C; then
new_home fallback live spare reserve
write_usage spare 0 98
write_usage reserve 0 100
FLAGS=(--week-at 100 --credit-fallback reserve)
replay "${F[@]}"
watch_stop
log="$(rotate_log)"
show
[[ $MOVED -ge 0 ]] || soft "case C: no move"
grep -q " swap $LIVE->reserve " <<< "$log" || soft "case C: no swap $LIVE->reserve"
grep -q "moving onto credit fallback reserve" <<< "$log" || soft "case C: the fallback line does not say it was taken"
! grep -q " swap $LIVE->spare " <<< "$log" || soft "case C: the 98 per cent target was taken"
[[ "$(live_token)" == "qa-reserve" ]] || soft "case C: ~/.claude holds $(live_token)"
pass "case C: the watch moved onto the credit fallback while the live login read room, with no plan login that could last"
fi

# --- Case D: a print-mode session waits for the move and continues -------------
if want D; then
# The live login has room, so the watch stays until the stop is handed on.
# The session's 429 is a spend limit: the hook hands it to the real
# `amplihack profile note-limit`, which records it, and the watch moves.
new_home print-mode live spare
write_usage live 30 40
write_usage spare 0 20
FLAGS=()
watch_start
# Two cycles, so the stop comes well after the setup's own switch record:
# a stop within a second of a swap is one on the outgoing login.
cycle_wait 1 $((INTERVAL * 3 + 30)) || soft "case D: no second cycle"
sleep "$SETTLE"
swapped && soft "case D: the watch moved before the stop"
# The stop as Claude Code prints a spend limit, with the reset it states.
STOP_TEXT="You've hit your individual spend limit · run /usage-credits to raise it, or visit claude.ai/admin-settings/usage · your weekly limit resets $(date -u -d '+3 days' '+%b %-d, %-I%P') (UTC)"
transcript="$WORK/transcript.jsonl"
printf '{"type":"assistant","timestamp":"%s"}\n' "$(date -u -d '-2 seconds' +%Y-%m-%dT%H:%M:%S.000Z)" > "$transcript"
payload="$(printf '{"hook_event_name":"StopFailure","session_id":"qa-3977-print","transcript_path":"%s","error":"rate_limit","error_details":"429","last_assistant_message":"%s"}' \
  "$transcript" "$STOP_TEXT")"
printf '%s' "$payload" > "$WORK/payload.json"
# A stand-in `claude -p`: a shell named claude, with -p in its arguments,
# that runs the hook as Claude Code runs a hook command.
hook_started=$SECONDS
# shellcheck disable=SC2046
env -C "$WORK" -i $(cli_env | sed 's/AMPLIHACK_TEST_PROC_ROOT=[^ ]*//') \
  HOOK="$HOOKS" AMPLIHACK_CLAUDE_PROFILE_ROOT="$ROOT" AMPLIHACK_CLAUDE_AUTO_SWITCH=1 \
  AMPLIHACK_AMPLIHACK_BINARY_PATH="$BIN" \
  bash -c 'exec -a claude /bin/sh -c "\"\$HOOK\" limit-resume < \"\$1\"; exit \$?" claude "$0" -p step-prompt' \
  "$WORK/payload.json" > "$WORK/hook.out" 2> "$WORK/hook.err" &
HOOK_PID=$!
echo "  $ claude -p step-prompt   (stand-in; runs amplihack-hooks limit-resume, pid <hook>)"
# Before the move: the hook is still running.
end=$((SECONDS + INTERVAL * 3 + 30))
before_move="no"
while (( SECONDS < end )) && ! swapped; do
  kill -0 "$HOOK_PID" 2>/dev/null && before_move="yes" || before_move="no"
  sleep 0.2
done
swapped || { soft "case D: the watch did not move after the hand-off"; kill_hook; }
echo "  the hook was running when the swap line was written: $before_move"
# After the move the hook ends on its own; a driver bound of 30 s.
end=$((SECONDS + 30))
while (( SECONDS < end )) && kill -0 "$HOOK_PID" 2>/dev/null; do sleep 0.2; done
kill -0 "$HOOK_PID" 2>/dev/null && { soft "case D: the hook was still running 30 s after the move"; kill_hook; }
hook_status=0
wait "$HOOK_PID" || hook_status=$?
HOOK_PID=""
echo "  the hook exited $hook_status, $((SECONDS - hook_started)) s after it started"
sed 's/^/  stderr: /' "$WORK/hook.err"
watch_stop
log="$(rotate_log)"
show
resume_log="$ROOT/.auto-switch.d/resume/resume.log"
[[ ! -f "$resume_log" ]] || sed 's/^/  resume.log: /' "$resume_log"
[[ "$before_move" == yes ]] || soft "case D: the hook had ended before the move"
[[ $hook_status -eq 2 ]] || soft "case D: the hook exited $hook_status, not 2"
grep -q . "$WORK/hook.err" || soft "case D: no resume message on stderr"
grep -q " swap $LIVE->spare " <<< "$log" || soft "case D: no swap $LIVE->spare"
[[ -f "$resume_log" ]] && grep -q "detail=not-interactive" "$resume_log" && grep -q "swap_live=spare" "$resume_log" \
  || soft "case D: resume.log does not record the wake on the swap to spare"
pass "case D: the print-mode session waited for the watch's move and was woken with exit 2"
fi

[[ $FAILED -eq 0 ]] || fail "one or more cases failed"
echo "MOVE_BEFORE_LIMIT_QA_PASSED"
