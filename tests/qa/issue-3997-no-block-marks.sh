#!/usr/bin/env bash
# Issue #3997: outside-in acceptance test of the built binary. The rotator
# keeps no block marks: a limit that names no model is a one-time event
# that the next cycle reads and removes, and every later decision comes from
# readings and from calls made in that cycle.
#
# Each case runs one real `amplihack profile rotate watch` process against a
# temporary HOME, a fake `claude`, an empty stand-in process table
# (AMPLIHACK_TEST_PROC_ROOT) and a loopback stand-in for the usage and
# profile endpoints (`socat`, bound to 127.0.0.1 only). No real login, no
# network, no real profile root. After each case it prints the rotate-log
# lines the case wrote and the ledger's content.
#
#   A. A credit login at its spend limit while no plan login has room. Both
#      plan logins read their session at 100 per cent. The credit login's
#      `/usage` reads room, but its accepted-call check answers with a spend
#      limit. The watch does not move onto it, and the next cycle calls it
#      again, since nothing is stored. Once the call is accepted, the next
#      cycle moves onto it.
#   B. A plan login meets a spend limit its reading does not show, with no
#      model named. The real `amplihack profile note-limit` hands it on. The
#      watch wakes, moves once, and makes no move back while the new live
#      login reads room. When that login then reads its session at 100 per
#      cent, the watch moves back to the first login on its reading: no mark
#      keeps it out.
#   C. A recipe step on the API-key profile meets a key error (credit
#      balance too low). The real `amplihack claude --subprocess-safe` step
#      hands it on. The cycle that reads the event does not move onto the
#      API key and makes no call on it: the event alone keeps it out. In each of the next QA_LOOP_CYCLES cycles (default 3) no
#      plan login has room, so the cycle would move onto the key, and it
#      first makes the accepted-call check on it. The key still answers with
#      its error, so each of those cycles keeps it out. The case counts the
#      calls that reached the exhausted key from the first key error to the
#      recovery: one check in the cycle before the step, the step itself,
#      none in the event cycle, one check per later cycle and no later step.
#      Once the key serves again, the next cycle's call is accepted
#      and the cycle moves onto it.
#
# Every case checks that the ledger holds no `overflow_blocked` or
# `platform_block` map, that the hand-off folder is empty after the cycle
# that read it, and that no rotate-log line the case wrote names a block.
# A loop (moves back and forth, or calls repeated with no change) is printed
# as the lines show it.
#
# Needs socat (Linux). Runs locally and is not part of CI.
#
# Usage: AMPLIHACK_QA_BINARY=target/debug/amplihack \
#        bash tests/qa/issue-3997-no-block-marks.sh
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
INTERVAL="${QA_WATCH_INTERVAL:-15}"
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
  if [[ -z "${QA_KEEP:-}" && -n "$WORK" && "$WORK" == "${TMPDIR:-/tmp}"/no-marks-qa.* && -d "$WORK" ]]; then
    rm -rf -- "$WORK"
  fi
}
trap cleanup EXIT
WORK="$(mktemp -d "${TMPDIR:-/tmp}/no-marks-qa.XXXXXX")"
[[ "$WORK" =~ ^[A-Za-z0-9._/-]+$ ]] || fail "unsuitable scratch folder name: $WORK"

FX="$WORK/fx"
QA_BIN_DIR="$WORK/bin"
mkdir -p "$FX/usage" "$FX/profile" "$QA_BIN_DIR" "$WORK/tmp"
chmod 700 "$WORK/tmp"

# --- The fake claude ---------------------------------------------------------------
# The login a run is for is the base name of CLAUDE_CONFIG_DIR, or `home` for
# ~/.claude. It answers:
#   --version, and `auth status` (fails: the sign-in end stays unread);
#   `-p /usage` under a credit login: $WORK/usage-text.<login>;
#   the accepted-call check: a spend limit while $WORK/spent.<login> exists,
#     else the text of $WORK/step-error.<login> on stderr and exit 1 while
#     that exists (the key error of case C), else `ok`; each call is
#     recorded in $WORK/entry-calls;
#   any other `-p` run (a recipe step, its prompt on stdin): the text of
#     $WORK/step-error.<login> on
#     stderr and exit 1 when it exists, else `done`; recorded in
#     $WORK/step-calls.
# Anything else is recorded in $WORK/claude-calls and fails.
cat > "$QA_BIN_DIR/claude" <<CLAUDE
#!/usr/bin/env bash
if [[ "\${1:-}" == "--version" ]]; then echo "2.1.319 (Claude Code)"; exit 0; fi
if [[ "\${1:-} \${2:-}" == "auth status" ]]; then exit 1; fi
who=home
[[ -z "\${CLAUDE_CONFIG_DIR:-}" ]] || who="\$(basename "\$CLAUDE_CONFIG_DIR")"
if [[ "\${1:-} \${2:-}" == "-p /usage" && -f "$WORK/usage-text.\$who" ]]; then
  cat "$WORK/usage-text.\$who"
  exit 0
fi
if [[ "\${1:-} \${2:-}" == "-p Reply with the single word ok." ]]; then
  if [[ -f "$WORK/spent.\$who" ]]; then
    printf '%s spend-limit\n' "\$who" >> "$WORK/entry-calls"
    echo "You've hit your individual spend limit · run /usage-credits to raise it"
    exit 1
  fi
  if [[ -f "$WORK/step-error.\$who" ]]; then
    printf '%s key-error\n' "\$who" >> "$WORK/entry-calls"
    cat "$WORK/step-error.\$who" >&2
    exit 1
  fi
  printf '%s ok\n' "\$who" >> "$WORK/entry-calls"
  echo ok
  exit 0
fi
if [[ " \$* " == *" -p "* || " \$* " == *" -p" ]]; then
  printf '%s\n' "\$who" >> "$WORK/step-calls"
  if [[ -f "$WORK/step-error.\$who" ]]; then
    cat "$WORK/step-error.\$who" >&2
    exit 1
  fi
  echo done
  exit 0
fi
printf '%s %s\n' "\$who" "\$*" >> "$WORK/claude-calls"
exit 1
CLAUDE
chmod +x "$QA_BIN_DIR/claude"

# --- The stand-in endpoints ------------------------------------------------------
# GET /api/oauth/usage and /api/oauth/profile answer for a bearer token
# `qa-<name>` from $FX/usage/<name>.json and $FX/profile/<name>.json.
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
    reply "200 OK" "$(cat "$FIX/usage/$name.json")" ;;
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
now=$(date +%s)
# Every window resets well beyond the default 30-minute overflow wait.
RESET_SESSION="$(date -u -d "@$((now + 4 * 3600))" +%Y-%m-%dT%H:%M:%S+00:00)"
RESET_WEEK="$(date -u -d "@$((now + 3 * 86400))" +%Y-%m-%dT%H:%M:%S+00:00)"
write_usage() { # name session week
  printf '{"five_hour":{"utilization":%s,"resets_at":"%s"},"seven_day":{"utilization":%s,"resets_at":"%s"}}' \
    "$2" "$RESET_SESSION" "$3" "$RESET_WEEK" > "$FX/usage/$1.json.tmp"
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
# A credit login's own `/usage` text: session and week with room.
when() { date -u -d "@$1" '+%b %-d, %-I:%M%P'; }
write_usage_text() { # name session week
  printf '%s\n\n%s\n%s\n' \
    "You are currently using your subscription to power your Claude Code usage" \
    "Current session: $2% used · resets $(when $((now + 4 * 3600))) (UTC)" \
    "Current week (all models): $3% used · resets $(when $((now + 3 * 86400))) (UTC)" \
    > "$WORK/usage-text.$1"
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
# Plan logins are read directly. A credit login is read only with
# `claude -p /usage`, so a case with one runs its watch with the variable
# empty, the default order: plan logins are still read directly.
PROBE_MODE=direct
cli_env() { # the environment every amplihack run gets
  echo HOME="$QA_HOME" PATH="$QA_BIN_DIR:/usr/bin:/bin" TERM=dumb TMPDIR="$WORK/tmp" \
    AMPLIHACK_SKIP_AUTO_INSTALL=1 AMPLIHACK_TEST_HOME_GUARD=1 \
    AMPLIHACK_TEST_PROC_ROOT="$PROCT" \
    AMPLIHACK_PROFILE_USAGE_API_BASE="http://127.0.0.1:$PORT" \
    AMPLIHACK_PROFILE_USAGE_TOKEN_URL="http://127.0.0.1:$PORT/oauth/token" \
    AMPLIHACK_PROFILE_USAGE_PROBE="$PROBE_MODE"
}
run_cli() { # args; stdout to $WORK/stdout, stderr to $WORK/stderr, status in $STATUS
  set +e
  # shellcheck disable=SC2046
  (cd "$WORK" && env -i $(cli_env) "$BIN" "$@") > "$WORK/stdout" 2> "$WORK/stderr"
  STATUS=$?
  set -e
}
live_token() { tr -d ' \n' < "$QA_HOME/.claude/.credentials.json" | sed -n 's/.*"accessToken":"\([^"]*\)".*/\1/p'; }

# Auto-switch on, as a host running the watch has it. `overflow add` keeps
# the setting it finds, so this runs again after each one.
auto_switch_on() {
  run_cli profile auto-switch on
  [[ $STATUS -eq 0 ]] || { cat "$WORK/stderr" >&2; fail "profile auto-switch on"; }
}

new_home() { # case name, then the plan logins: a fresh HOME, each stored, `live` in ~/.claude
  local name=$1 who
  shift
  new_table "$name"
  PROBE_MODE=direct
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
  auto_switch_on
  rm -f -- "$WORK"/entry-calls "$WORK"/step-calls "$WORK"/spent.* "$WORK"/step-error.* "$WORK"/usage-text.*
  mark_log
}

# A credit login: a plan login file, marked with `overflow add`, read with
# `claude -p /usage`.
add_credit() { # name session week
  run_cli profile add "$1"
  [[ $STATUS -eq 0 ]] || { cat "$WORK/stderr" >&2; fail "profile add $1"; }
  write_login "$ROOT/$1" "$1"
  write_profile "$1"
  write_usage "$1" "$2" "$3"
  write_usage_text "$1" "$2" "$3"
  run_cli profile seed-record "$1" --write
  [[ $STATUS -eq 0 ]] || { cat "$WORK/stderr" >&2; fail "profile seed-record $1"; }
  run_cli profile overflow add "$1"
  [[ $STATUS -eq 0 ]] || { cat "$WORK/stderr" >&2; fail "profile overflow add $1"; }
  auto_switch_on
}

# The API-key profile `console`: an empty login file and a key setting
# (a stand-in value, never a key), marked with `overflow add`. The key in
# `~/.claude.json` lets the login check pass after a swap.
add_api_key() {
  run_cli profile add console
  [[ $STATUS -eq 0 ]] || { cat "$WORK/stderr" >&2; fail "profile add console"; }
  printf '{}' > "$ROOT/console/.credentials.json"
  chmod 600 "$ROOT/console/.credentials.json"
  printf '{"primaryApiKey":"qa-stand-in-not-a-key","numStartups":3}' > "$ROOT/console/.claude.json"
  chmod 600 "$ROOT/console/.claude.json"
  jq -c '.primaryApiKey = "qa-stand-in-not-a-key"' "$QA_HOME/.claude.json" > "$WORK/claude.json.new"
  cat "$WORK/claude.json.new" > "$QA_HOME/.claude.json"
  rm -f -- "$WORK/claude.json.new"
  run_cli profile overflow add console
  [[ $STATUS -eq 0 ]] || { cat "$WORK/stderr" >&2; fail "profile overflow add console"; }
  auto_switch_on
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
ledger_file() { echo "$ROOT/.auto-switch.d/rotate/ledger.json"; }
handoffs() { find "$ROOT/.auto-switch.d/rotate/handoff" -type f 2>/dev/null | wc -l; }
cycle_lines() { local n; n=$(rotate_log | grep -c " cycle live=" || true); echo "${n:-0}"; }
swaps() { local n; n=$(rotate_log | grep -cE " swap [a-z0-9-]+->" || true); echo "${n:-0}"; }

watch_start() {
  # No subshell: `env` replaces itself with the binary, so $! is the watch itself.
  # shellcheck disable=SC2046
  env -C "$WORK" -i $(cli_env) "$BIN" profile rotate watch --interval "$INTERVAL" \
    > "$WORK/watch.out" 2> "$WORK/watch.err" &
  WATCH_PID=$!
  echo "  $ amplihack profile rotate watch --interval $INTERVAL   (pid <watch>)"
}
watch_stop() {
  [[ -z "$WATCH_PID" ]] || { kill "$WATCH_PID" 2>/dev/null || true; wait "$WATCH_PID" 2>/dev/null || true; }
  WATCH_PID=""
}
# Waits until the rotate log has more than $1 cycle lines, at most $2
# seconds, then lets the cycle finish.
cycle_wait() { # count seconds
  local end=$((SECONDS + $2))
  while (( SECONDS < end )); do
    if [[ "$(cycle_lines)" -gt "$1" ]]; then sleep "$SETTLE"; return 0; fi
    kill -0 "$WATCH_PID" 2>/dev/null || return 1
    sleep 0.3
  done
  return 1
}
# Waits for the next cycle after the ones logged so far.
next_cycle() { # label
  cycle_wait "$(cycle_lines)" $((INTERVAL * 3 + 30)) || soft "no cycle line: $1"
}

show() { # label
  echo "  --- rotate log, $1 ---"
  local lines
  lines="$(rotate_log)"
  [[ -z "$lines" ]] || grep -v 'sessions archive' <<< "$lines" | sed 's/^/  | /' || true
  echo "  --- ledger, $1 ---"
  if [[ -f "$(ledger_file)" ]]; then
    jq . "$(ledger_file)" | sed 's/^/  | /'
  else
    echo "  | (no ledger)"
  fi
  echo "  hand-off files waiting: $(handoffs)"
}
# What every case must hold: no stored mark, no waiting hand-off, no line
# naming a block.
no_marks() { # case
  if [[ -f "$(ledger_file)" ]] && grep -qE '"(overflow_blocked|platform_block)"' "$(ledger_file)"; then
    soft "case $1: the ledger holds a block map"
  fi
  [[ "$(handoffs)" -eq 0 ]] || soft "case $1: $(handoffs) hand-off files were left unread"
  local lines
  lines="$(rotate_log)"
  if grep -qi 'block' <<< "$lines"; then
    soft "case $1: a rotate-log line names a block"
    grep -i 'block' <<< "$lines" | sed 's/^/  block line: /'
  fi
}

# QA_ONLY=<letters> runs only those cases, for diagnosis.
want() { [[ -z "${QA_ONLY:-}" || "$QA_ONLY" == *"$1"* ]]; }

# --- Case A: a credit login at its spend limit, no plan login with room ----------
if want A; then
echo "case A: a credit login at its spend limit while no plan login has room"
new_home credit-spent live spare
write_usage live 100 40
write_usage spare 100 60
add_credit cred 0 41
touch "$WORK/spent.cred"
mark_log
PROBE_MODE=""
watch_start
cycle_wait 0 $((INTERVAL * 3 + 30)) || soft "case A: no first cycle"
next_cycle "case A, second cycle"
show "two cycles with the credit login's call answered with a spend limit"
log="$(rotate_log)"
calls=$(grep -c '^cred spend-limit$' "$WORK/entry-calls" 2>/dev/null || true)
echo "  accepted-call checks on cred so far: ${calls:-0}, each answered with a spend limit"
[[ "$(live_token)" == "qa-$LIVE" ]] || soft "case A: ~/.claude holds $(live_token) after the declined calls"
! grep -qE " swap $LIVE->cred " <<< "$log" || soft "case A: the watch moved onto the spent credit login"
grep -q "credit login cred not entered this cycle; a call on it was answered with a spend limit" <<< "$log" \
  || soft "case A: no line says the call on cred met a spend limit"
[[ "${calls:-0}" -ge 2 ]] || soft "case A: cred was not called again in the second cycle"
no_marks A
# The limit lifts: the next cycle calls again and moves, as nothing is stored.
rm -f -- "$WORK/spent.cred"
mark_log
next_cycle "case A, after the limit lifted"
show "the cycle after the call is accepted"
log="$(rotate_log)"
watch_stop
grep -qE " swap $LIVE->cred .*reason=overflow-in" <<< "$log" || soft "case A: no move onto cred once its call was accepted"
[[ "$(live_token)" == "qa-cred" ]] || soft "case A: ~/.claude holds $(live_token), not qa-cred"
no_marks A
pass "case A: the spent credit login was called and passed over in each cycle, nothing was stored, and the cycle after its call was accepted moved onto it"
fi

# --- Case B: a plan login's limit its reading does not show ------------------------
if want B; then
echo "case B: a plan login meets a spend limit its reading does not show"
new_home plan-event live spare
write_usage live 30 40
write_usage spare 0 20
watch_start
cycle_wait 0 $((INTERVAL * 3 + 30)) || soft "case B: no first cycle"
[[ "$(swaps)" -eq 0 ]] || soft "case B: the watch moved before the limit"
show "the first cycle, both logins with room"
mark_log
STOP_TEXT="You've hit your individual spend limit · run /usage-credits to raise it, or visit claude.ai/admin-settings/usage"
noted=$SECONDS
set +e
# shellcheck disable=SC2046
printf '%s\n' "$STOP_TEXT" | (cd "$WORK" && env -i $(cli_env) "$BIN" profile note-limit "$LIVE") \
  > "$WORK/note.out" 2> "$WORK/note.err"
note_status=$?
set -e
echo "  $ amplihack profile note-limit $LIVE < stop text   (exit $note_status)"
sed 's/^/  stderr: /' "$WORK/note.err"
[[ $note_status -eq 0 ]] || soft "case B: note-limit exited $note_status"
echo "  hand-off files after note-limit: $(handoffs)"
cycle_wait 0 $((INTERVAL * 3 + 30)) || soft "case B: no cycle after the hand-off"
woke=$((SECONDS - noted))
show "the cycle that read the event"
log="$(rotate_log)"
echo "  the cycle line came $woke s after note-limit (interval $INTERVAL s)"
[[ $(grep -c "ALERT: login $LIVE hit its spend limit; handed to the next rotate cycle" <<< "$log") -eq 1 ]] \
  || soft "case B: note-limit did not write exactly one hand-off line"
grep -q "limit: login $LIVE hit its spend limit; no room this cycle" <<< "$log" \
  || soft "case B: the cycle did not read the event"
grep -qE " swap $LIVE->spare " <<< "$log" || soft "case B: no move $LIVE->spare on the event"
[[ "$(live_token)" == "qa-spare" ]] || soft "case B: ~/.claude holds $(live_token), not qa-spare"
no_marks B
# Two more cycles: the new live login reads room, so no move back.
mark_log
next_cycle "case B, the first cycle after the move"
next_cycle "case B, the second cycle after the move"
show "two cycles after the move, spare with room"
log="$(rotate_log)"
[[ "$(swaps)" -eq 0 ]] || soft "case B: the watch moved again while spare read room"
[[ "$(live_token)" == "qa-spare" ]] || soft "case B: ~/.claude holds $(live_token), not qa-spare"
no_marks B
# spare's session is spent: the next cycle decides from readings and moves
# back to live, which no mark keeps out.
write_usage spare 100 20
mark_log
next_cycle "case B, spare at 100 per cent"
show "the cycle after spare read its session at 100 per cent"
log="$(rotate_log)"
watch_stop
grep -qE " swap spare->$LIVE " <<< "$log" || soft "case B: no move back to $LIVE on its reading"
[[ "$(live_token)" == "qa-$LIVE" ]] || soft "case B: ~/.claude holds $(live_token), not qa-$LIVE"
no_marks B
pass "case B: one event gave one move, no move back while spare read room, and the login with the event was taken again on its reading"
fi

# --- Case C: an API-key error from a recipe step ----------------------------------
if want C; then
echo "case C: a recipe step on the API-key profile meets a key error"
new_home key-error live spare
write_usage live 30 40
write_usage spare 100 100
add_api_key
mark_log
watch_start
cycle_wait 0 $((INTERVAL * 3 + 30)) || soft "case C: no first cycle"
[[ "$(swaps)" -eq 0 ]] || soft "case C: the watch moved while $LIVE read room"
show "the first cycle, $LIVE with room"
# No plan login has room now. A step on console meets a key error first.
write_usage live 100 40
printf '%s\n' 'API Error: 400 {"type":"error","error":{"type":"invalid_request_error","message":"Your credit balance is too low to access the Anthropic API."}}' \
  > "$WORK/step-error.console"
# Since #3990 (main's behaviour, not this change), a nested launch pinned
# to an overflow profile is started on a plan login that the auto-switch
# readings (`usage.json`) show with room, and the watch's reads write those
# readings. So a stale reading with room sends a step pinned to the API key
# onto that plan login instead. One cycle therefore reads live at 100 per
# cent first, so the step stays on console. That cycle has no plan room
# either: its accepted-call check on the key (run with ~/.claude, which the
# fake names `home`) meets the key error, and it keeps the key out. Its
# call is counted, and the files are cleared before the step, so the event
# cycle's calls are counted on their own.
cp "$WORK/step-error.console" "$WORK/step-error.home"
rm -f -- "$WORK/step-calls" "$WORK/entry-calls"
mark_log
next_cycle "case C, $LIVE read at 100 per cent before the step"
show "the cycle that read $LIVE at 100 per cent, before the step"
log="$(rotate_log)"
! grep -qE " swap $LIVE->console " <<< "$log" || soft "case C: the watch moved onto the exhausted key before the step"
pre_calls=$(grep -c '^home key-error$' "$WORK/entry-calls" 2>/dev/null || true)
echo "  calls on the key in the cycle before the step: ${pre_calls:-0}"
[[ "${pre_calls:-0}" -eq 1 ]] || soft "case C: expected one call on the key before the step, got ${pre_calls:-0}"
no_marks C
rm -f -- "$WORK/entry-calls"
mark_log
stepped=$SECONDS
set +e
# shellcheck disable=SC2046
(cd "$WORK" && env -i $(cli_env) AMPLIHACK_CLAUDE_PROFILE=console AMPLIHACK_NONINTERACTIVE=1 \
  AMPLIHACK_CLAUDE_BINARY_PATH="$QA_BIN_DIR/claude" AMPLIHACK_NO_FRESHNESS_CHECK=1 \
  AMPLIHACK_SKIP_POWER_STEERING=1 AMPLIHACK_SKIP_REFLECTION=1 AMPLIHACK_ROTATE_AUTOSTART=0 \
  AMPLIHACK_GOVERNOR=off "$BIN" claude --subprocess-safe -- -p step) \
  > "$WORK/step.out" 2> "$WORK/step.err" < /dev/null
step_status=$?
set -e
echo "  $ AMPLIHACK_CLAUDE_PROFILE=console amplihack claude --subprocess-safe -- -p step   (exit $step_status)"
grep -E "API key|key|rotator|ALERT" "$WORK/step.err" | grep -v 'credit balance' | sed 's/^/  stderr: /' || true
grep -q '^console$' "$WORK/step-calls" 2>/dev/null || soft "case C: the step never ran claude under console"
cycle_wait 0 $((INTERVAL * 3 + 30)) || soft "case C: no cycle after the hand-off"
echo "  the cycle line came $((SECONDS - stepped)) s after the step started (interval $INTERVAL s)"
show "the cycle that read the key event"
log="$(rotate_log)"
grep -q "ALERT: login console hit its .*; handed to the next rotate cycle" <<< "$log" \
  || soft "case C: the step wrote no hand-off line for console"
grep -q "limit: login console hit its .*; no room this cycle" <<< "$log" \
  || soft "case C: the cycle did not read the key event"
! grep -qE " swap $LIVE->console " <<< "$log" || soft "case C: the watch moved onto the API key in the event cycle"
[[ "$(live_token)" == "qa-$LIVE" ]] || soft "case C: ~/.claude holds $(live_token) after the event cycle"
# The event alone keeps the key out of this cycle: it makes no call on the
# key (and the step's own run is in step-calls, not entry-calls).
event_calls=$(grep -c '^home ' "$WORK/entry-calls" 2>/dev/null || true)
step_runs=$(grep -cE '^(home|console)$' "$WORK/step-calls" 2>/dev/null || true)
echo "  calls on the key in the event cycle: ${event_calls:-0}; step runs on the key: ${step_runs:-0}"
[[ "${event_calls:-0}" -eq 0 ]] || soft "case C: the event cycle made ${event_calls:-0} calls on the key"
no_marks C
# The cycles after the event decide from readings and from this cycle's
# calls. No plan login has room, so each would move onto the API key, and
# each first makes the accepted-call check on it. The key still answers
# with its error, so each keeps it out. Nothing is stored between cycles.
LOOP_CYCLES="${QA_LOOP_CYCLES:-3}"
# The key's call runs with ~/.claude, where the key wins (the fake names it
# `home`), so it meets the same error.
cp "$WORK/step-error.console" "$WORK/step-error.home"
rm -f -- "$WORK/step-calls" "$WORK/entry-calls"
echo "  --- the $LOOP_CYCLES cycles after the event cycle, the key still exhausted ---"
for n in $(seq 1 "$LOOP_CYCLES"); do
  mark_log
  next_cycle "case C, cycle $n after the event"
  log="$(rotate_log)"
  moved="$(grep -oE " swap [a-z0-9-]+->[a-z0-9-]+ .*reason=[a-z-]+" <<< "$log" | sed 's/^ //' | paste -sd ';' - || true)"
  key_calls="$(grep -c '^home key-error$' "$WORK/entry-calls" 2>/dev/null || true)"
  echo "  cycle $n after the event: moves: ${moved:-none}; live after: $(live_token); calls on the key so far: ${key_calls:-0}"
  show "cycle $n after the event"
  ! grep -qE " swap $LIVE->console " <<< "$log" || soft "case C: cycle $n after the event moved onto the exhausted key"
  grep -q "API-key profile console not entered this cycle" <<< "$log" \
    || soft "case C: cycle $n after the event made no accepted-call check on the key"
  [[ "$(live_token)" == "qa-$LIVE" ]] || soft "case C: ~/.claude holds $(live_token) in cycle $n after the event"
  no_marks C
done
key_calls=$(grep -c '^home key-error$' "$WORK/entry-calls" 2>/dev/null || true)
step_calls=$(grep -cE '^(home|console)$' "$WORK/step-calls" 2>/dev/null || true)
echo "  over the $LOOP_CYCLES cycles after the event: ${key_calls:-0} accepted-call checks and ${step_calls:-0} steps reached the exhausted key; moves: $(swaps)"
[[ "${key_calls:-0}" -eq "$LOOP_CYCLES" ]] || soft "case C: expected one call on the key per cycle, got ${key_calls:-0}"
[[ "${step_calls:-0}" -eq 0 ]] || soft "case C: a step reached the exhausted key"
total=$(( ${pre_calls:-0} + ${step_runs:-0} + ${event_calls:-0} + ${key_calls:-0} + ${step_calls:-0} ))
echo "  calls that reached the exhausted key, from the first key error to the recovery: $total" \
  "(${pre_calls:-0} check before the step, ${step_runs:-0} step, ${event_calls:-0} in the event cycle," \
  "${key_calls:-0} checks in the $LOOP_CYCLES cycles after it, ${step_calls:-0} later steps)"
# The key serves again (its balance topped up): the next cycle's call is
# accepted and the cycle moves onto it, on that call alone.
rm -f -- "$WORK/step-error.console" "$WORK/step-error.home"
mark_log
next_cycle "case C, the key serves again"
show "the cycle after the key serves again"
log="$(rotate_log)"
watch_stop
grep -qE " swap $LIVE->console " <<< "$log" || soft "case C: no move onto the key once its call was accepted"
grep -q '^home ok$' "$WORK/entry-calls" 2>/dev/null || soft "case C: no accepted call on the key before the move"
echo "  then 1 accepted call on the key, and the move onto it"
no_marks C
pass "case C: the key error was one event that kept the key out of its cycle with no call, each later cycle kept the exhausted key out on a call made in that cycle, nothing was stored, and the key was taken once its call was accepted"
fi

[[ ! -s "$WORK/claude-calls" ]] || { echo "  unexpected claude calls:"; sed 's/^/  | /' "$WORK/claude-calls"; }
[[ $FAILED -eq 0 ]] || fail "one or more cases failed"
echo "NO_BLOCK_MARKS_QA_PASSED"
