#!/usr/bin/env bash
# Issue #3968: acceptance test for the rotate cycle's renewal of a candidate
# login whose short token lapses during the cycle.
#
# The candidate amplihack binary runs against a temporary HOME, a fake
# `claude`, an empty stand-in process table (AMPLIHACK_TEST_PROC_ROOT), and a
# loopback stand-in for the usage, profile and token endpoints (`socat`,
# bound to 127.0.0.1 only). No real login, no network, no real profile root.
#
# The cycle takes its clock once, in whole seconds, before it reads the
# candidates. The stand-in answers every request for login `aa-slow` after
# SLOW seconds, so the candidates read after it are read later than that
# clock. A login whose token lapses LAPSE milliseconds after the cycle
# starts is not expired on the cycle clock and expired when it is read: the
# gap in #3968. Cases:
#
#   1. `bb-lapse` lapses within the cycle and has a refresh token the
#      stand-in accepts. It gets exactly one refresh, is read in the same
#      cycle and the live login moves to it. No `no account` skip and no
#      `token expired` alert name it.
#   2. The live login lapses within the cycle. The cycle sends it no refresh.
#   3. `bb-lapse` lapses within the cycle and is leased to another folder.
#      It is skipped as leased, as before, and no refresh is sent for it.
#   4. A failed renewal leaves the login out with its own alert, and the
#      other candidates are still read:
#      4a. the token server rejects the refresh (HTTP 400): `needs sign-in`,
#          one refresh;
#      4b. the login has no refresh token: `needs sign-in`, no refresh;
#      4c. the token server answers 503: `no account`, the alert naming the
#          refresh's reason, never a bare `token expired`.
#   5. One `rotate watch` process: the first cycle's renewal of `bb-lapse`
#      fails, the token server then accepts, and the next interval cycle
#      renews `bb-lapse`, reads it and moves the live login to it, with one
#      alert in all and no re-exec.
#
# Needs socat (Linux). Runs locally and is not part of CI.
#
# Usage: AMPLIHACK_QA_BINARY=target/debug/amplihack bash tests/qa/issue-3968-lapsed-candidate.sh
set -euo pipefail

fail() { echo "FAIL: $*" >&2; exit 1; }
# A case's assertion: noted, and the driver goes on, so one run records every case.
FAILED=0
CASE_FAILED=0
soft() { echo "FAIL: $*"; FAILED=1; CASE_FAILED=1; }
pass() { [[ $CASE_FAILED -eq 1 ]] || echo "PASS: $*"; CASE_FAILED=0; }

if [[ -z "${AMPLIHACK_QA_BINARY:-}" || ! -x "${AMPLIHACK_QA_BINARY:-}" ]]; then
  fail "AMPLIHACK_QA_BINARY must name an executable candidate amplihack binary"
fi
command -v socat >/dev/null 2>&1 || fail "socat is required for the stand-in endpoints"
BIN="$(cd "$(dirname "$AMPLIHACK_QA_BINARY")" && pwd)/$(basename "$AMPLIHACK_QA_BINARY")"
SLOW="${QA_SLOW_SECS:-2}"
LAPSE="${QA_LAPSE_MS:-1200}"

SOCAT_PID=""
DRAIN_PID=""
WORK=""
cleanup() {
  [[ -z "${WATCH_PID:-}" ]] || kill "$WATCH_PID" 2>/dev/null || true
  [[ -z "$DRAIN_PID" ]] || kill "$DRAIN_PID" 2>/dev/null || true
  [[ -z "$SOCAT_PID" ]] || kill "$SOCAT_PID" 2>/dev/null || true
  wait 2>/dev/null || true
  if [[ -n "$WORK" && "$WORK" == "${TMPDIR:-/tmp}"/lapsed-candidate-qa.* && -d "$WORK" ]]; then
    rm -rf -- "$WORK"
  fi
}
trap cleanup EXIT
WORK="$(mktemp -d "${TMPDIR:-/tmp}/lapsed-candidate-qa.XXXXXX")"
[[ "$WORK" =~ ^[A-Za-z0-9._/-]+$ ]] || fail "unsuitable scratch folder name: $WORK"

FX="$WORK/fx"
QA_BIN_DIR="$WORK/bin"
mkdir -p "$FX/usage" "$FX/profile" "$FX/token" "$QA_BIN_DIR" "$WORK/tmp"
chmod 700 "$WORK/tmp"
: > "$FX/posts"

cat > "$QA_BIN_DIR/claude" <<CLAUDE
#!/usr/bin/env bash
if [[ "\${1:-}" == "--version" ]]; then echo "2.1.319 (Claude Code)"; exit 0; fi
printf '%s\n' "\$*" >> "$WORK/claude-calls"
exit 1
CLAUDE
chmod +x "$QA_BIN_DIR/claude"

# --- The stand-in endpoints ------------------------------------------------------
# GET /api/oauth/usage and /api/oauth/profile answer for a bearer token
# `qa-<name>`. POST /oauth/token answers a refresh token `rt-<name>` with the
# status in $FX/token/<name> (200 when absent) and logs `<name>` to $FX/posts.
cat > "$WORK/handler.sh" <<'HANDLER'
#!/usr/bin/env bash
set -u
FIX="${QA_FIXTURE:?}"
SLOW="${QA_SLOW:?}"
reply() { # status text, body
  printf 'HTTP/1.1 %s\r\nContent-Type: application/json\r\nContent-Length: %d\r\nConnection: close\r\n\r\n%s' \
    "$1" "${#2}" "$2"
}
IFS= read -r -t 10 -n 2048 request || exit 0
request=${request%$'\r'}
auth=""
length=0
count=0
while IFS= read -r -t 10 -n 4096 header; do
  header=${header%$'\r'}
  [[ -n "$header" ]] || break
  lower=$(printf '%s' "${header%%:*}" | tr '[:upper:]' '[:lower:]')
  case "$lower" in
    authorization) auth=${header#*: } ;;
    content-length) length=${header#*: } ;;
  esac
  count=$((count + 1))
  [[ $count -lt 64 ]] || exit 0
done
read -r method path _ <<< "$request"
path=${path%%\?*}
if [[ "$method" == "POST" && "$path" == "/oauth/token" ]]; then
  [[ "$length" =~ ^[0-9]{1,4}$ ]] || { reply "400 Bad Request" '{"error":"invalid_request"}'; exit 0; }
  IFS= read -r -t 10 -N "$length" body || true
  if [[ ! "$body" =~ \"refresh_token\":\"rt-([a-z0-9][a-z0-9-]{0,63})\" ]]; then
    reply "400 Bad Request" '{"error":"invalid_grant"}'; exit 0
  fi
  name=${BASH_REMATCH[1]}
  printf '%s\n' "$name" >> "$FIX/posts"
  printf '%s %s\n' "$(date -u +%H:%M:%S.%3N)" "$name" >> "$FIX/posts-at"
  status=$(cat "$FIX/token/$name" 2>/dev/null || echo 200)
  case "$status" in
    200) reply "200 OK" "{\"access_token\":\"qa-$name\",\"refresh_token\":\"rt-$name\",\"expires_in\":28800}" ;;
    400) reply "400 Bad Request" '{"error":"invalid_grant"}' ;;
    *) reply "503 Service Unavailable" '{"error":"unavailable"}' ;;
  esac
  exit 0
fi
token=${auth#Bearer }
if [[ ! "$token" =~ ^qa-([a-z0-9][a-z0-9-]{0,63})$ ]]; then
  reply "401 Unauthorized" '{"error":"unauthorized"}'; exit 0
fi
name=${BASH_REMATCH[1]}
[[ "$name" != "aa-slow" ]] || sleep "$SLOW"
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
QA_FIXTURE="$FX" QA_SLOW="$SLOW" socat -d -d -T 15 \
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
# The live login is over the session threshold. `bb-lapse` has the most room,
# so the live login moves to it when it is a candidate. `cc-spare` has less.
# `dd-host` is the folder a leased login is lent to in case 3.
LIVE=live
ALL=(live aa-slow bb-lapse cc-spare dd-host)
RESET_SESSION="$(date -u -d '+3 hours' +%Y-%m-%dT%H:00:00+00:00)"
RESET_WEEK="$(date -u -d '+3 days' +%Y-%m-%dT09:00:00+00:00)"
write_usage() { # name session week
  printf '{"five_hour":{"utilization":%s,"resets_at":"%s"},"seven_day":{"utilization":%s,"resets_at":"%s"}}' \
    "$2" "$RESET_SESSION" "$3" "$RESET_WEEK" > "$FX/usage/$1.json"
}
write_profile() { # name
  printf '{"account":{"uuid":"u-%s","email":"%s@example.invalid"},"organization":{"uuid":"org-a"}}' \
    "$1" "$1" > "$FX/profile/$1.json"
}
write_login() { # directory name [expiresAt] [refresh: yes|no]
  local at=${3:-4102444800000} refresh=${4:-yes} rt=""
  [[ "$refresh" == no ]] || rt=",\"refreshToken\":\"rt-$2\""
  mkdir -p "$1"
  printf '{"claudeAiOauth":{"accessToken":"qa-%s","expiresAt":%s%s}}' "$2" "$at" "$rt" > "$1/.credentials.json"
  chmod 600 "$1/.credentials.json"
  printf '{"oauthAccount":{"accountUuid":"u-%s","emailAddress":"%s@example.invalid","organizationUuid":"org-a"}}' \
    "$2" "$2" > "$1/.claude.json"
  chmod 600 "$1/.claude.json"
}
write_usage live 97 60
write_usage aa-slow 40 40
write_usage bb-lapse 5 5
write_usage cc-spare 30 30
write_usage dd-host 50 50
for who in "${ALL[@]}" start; do write_profile "$who"; done

PROCT=""
new_table() { # case name: an empty stand-in process table
  PROCT="$WORK/tmp/proc.$1"
  rm -rf -- "$PROCT"
  mkdir -p "$PROCT/self"
  chmod 700 "$PROCT"
  printf 'HOME=/stand-in\0' > "$PROCT/self/environ"
}

# One readable process: a `claude` whose environment names a profile folder.
session_on() { # pid folder
  local dir="$PROCT/$1" uidn
  uidn="$(id -u)"
  mkdir -p "$dir"
  printf 'Name:\tclaude\nState:\tS (sleeping)\nUid:\t%s\t%s\t%s\t%s\n' "$uidn" "$uidn" "$uidn" "$uidn" > "$dir/status"
  printf '%s\0' claude > "$dir/cmdline"
  printf 'CLAUDE_CONFIG_DIR=%s\0' "$2" > "$dir/environ"
}

QA_HOME=""
ROOT=""
run_cli() { # args; stdout to $WORK/stdout, stderr to $WORK/stderr, status in $STATUS
  set +e
  (cd "$WORK" && env -i \
    HOME="$QA_HOME" \
    PATH="$QA_BIN_DIR:/usr/bin:/bin" \
    TERM=dumb \
    TMPDIR="$WORK/tmp" \
    AMPLIHACK_SKIP_AUTO_INSTALL=1 \
    AMPLIHACK_TEST_HOME_GUARD=1 \
    AMPLIHACK_TEST_PROC_ROOT="$PROCT" \
    AMPLIHACK_PROFILE_USAGE_API_BASE="http://127.0.0.1:$PORT" \
    AMPLIHACK_PROFILE_USAGE_TOKEN_URL="http://127.0.0.1:$PORT/oauth/token" \
    AMPLIHACK_PROFILE_USAGE_PROBE=direct \
    "$BIN" "$@") > "$WORK/stdout" 2> "$WORK/stderr"
  STATUS=$?
  set -e
}

live_token() { tr -d ' \n' < "$QA_HOME/.claude/.credentials.json" | sed -n 's/.*"accessToken":"\([^"]*\)".*/\1/p'; }

new_home() { # case name: a fresh HOME, every login stored, the live one in ~/.claude
  new_table "$1"
  QA_HOME="$WORK/home.$1"
  ROOT="$QA_HOME/.amplihack/claude-profiles"
  rm -rf -- "$QA_HOME"
  mkdir -p "$QA_HOME/.claude"
  chmod 700 "$QA_HOME" "$QA_HOME/.claude"
  write_login "$QA_HOME/.claude" start
  mv "$QA_HOME/.claude/.claude.json" "$QA_HOME/.claude.json"
  local who
  for who in "${ALL[@]}"; do
    run_cli profile add "$who"
    [[ $STATUS -eq 0 ]] || { cat "$WORK/stderr" >&2; fail "profile add $who"; }
    write_login "$ROOT/$who" "$who"
  done
  for who in "${ALL[@]}"; do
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
  : > "$FX/posts"
  rm -f -- "$FX/token/bb-lapse"
  mark_log
}

lapse_soon() { echo $(( $(date +%s%3N) + LAPSE )); }
expiry_of() { tr -d ' \n' < "$1/.credentials.json" | sed -n 's/.*"expiresAt":\([0-9]*\).*/\1/p'; }
posts_for() { grep -cx -- "$1" "$FX/posts" || true; }
# The rotate log's lines from the last mark on: the cycle's own lines, not the setup's.
LOG_MARK=0
mark_log() {
  local file="$ROOT/.auto-switch.d/rotate/rotate.log"
  LOG_MARK=0
  [[ ! -f "$file" ]] || LOG_MARK=$(wc -l < "$file")
}
rotate_log() {
  local file="$ROOT/.auto-switch.d/rotate/rotate.log"
  [[ -f "$file" ]] || { echo "FAIL: the rotator wrote no rotate.log" >&2; return 1; }
  tail -n "+$((LOG_MARK + 1))" "$file"
}
show() { # the command, the cycle's own lines and the stand-in's refresh log
  echo "  $ amplihack profile rotate ${FLAGS[*]}   (exit $STATUS)"
  sed 's/^/  | /' <<< "$log"
  echo "  refresh POSTs: $(tr '\n' ' ' < "$FX/posts")"
  [[ -z "${QA_TRACE:-}" ]] || { sed 's/^/  post at /' "$FX/posts-at" 2>/dev/null; sed 's/^/  stderr: /' "$WORK/stderr"; }
  : > "$FX/posts-at"
}
FLAGS=(--session-at 95 --week-at 98 --margin 3 --upgrade-margin 30 --hold 3600)

# --- Case 1: renewed, then a candidate ----------------------------------------------
new_home renewed
write_login "$ROOT/bb-lapse" bb-lapse "$(lapse_soon)"
run_cli profile rotate "${FLAGS[@]}"
log="$(rotate_log)"
show
[[ $STATUS -eq 0 ]] || { cat "$WORK/stderr" >&2; fail "case 1: rotate exited $STATUS"; }
[[ "$(posts_for bb-lapse)" == 1 ]] || soft "case 1: bb-lapse got $(posts_for bb-lapse) refresh POSTs, not 1"
[[ "$(wc -l < "$FX/posts")" -eq 1 ]] || soft "case 1: refreshes for other logins: $(tr '\n' ' ' < "$FX/posts")"
! grep -q "skip: bb-lapse " <<< "$log" || soft "case 1: bb-lapse was skipped"
! grep -q "ALERT: .*bb-lapse" <<< "$log" || soft "case 1: an alert names bb-lapse"
! grep -q "token expired" <<< "$log" || soft "case 1: the log says token expired"
grep -q " swap $LIVE->bb-lapse " <<< "$log" || soft "case 1: the live login did not move to bb-lapse"
[[ "$(live_token)" == "qa-bb-lapse" ]] || soft "case 1: ~/.claude holds $(live_token)"
pass "case 1: the lapsed candidate got one refresh, was read in the same cycle and the live login moved to it"

# --- Case 2: the live login is not renewed by the cycle ------------------------------
new_home live
at="$(lapse_soon)"
write_login "$QA_HOME/.claude" "$LIVE" "$at"
write_usage live 40 40
run_cli profile rotate "${FLAGS[@]}"
log="$(rotate_log)"
write_usage live 97 60
show
[[ $STATUS -eq 0 ]] || { cat "$WORK/stderr" >&2; fail "case 2: rotate exited $STATUS"; }
[[ "$(posts_for "$LIVE")" == 0 ]] || soft "case 2: the cycle sent $(posts_for "$LIVE") refreshes for the live login"
[[ "$(expiry_of "$QA_HOME/.claude")" == "$at" ]] || soft "case 2: the live login's token was changed"
pass "case 2: no refresh for the live login, whose token lapsed during the cycle"

# --- Case 3: a leased login is not renewed -------------------------------------------
# bb-lapse is lent to dd-host, where a session runs, so recovery keeps the
# lease. Its own folder keeps its lapsing token, which the cycle would renew
# if it reached the identity step.
new_home leased
write_login "$ROOT/bb-lapse" bb-lapse "$(lapse_soon)"
session_on 4300001 "$ROOT/dd-host"
printf '{"version":1,"hosts":{"dd-host":{"live":"bb-lapse","swapped_at":%s,"pre_swap_fingerprint":null}}}' \
  "$(date +%s)" > "$ROOT/.auto-switch.d/ledger.json"
chmod 600 "$ROOT/.auto-switch.d/ledger.json"
run_cli profile rotate "${FLAGS[@]}"
log="$(rotate_log)"
show
[[ $STATUS -eq 0 ]] || { cat "$WORK/stderr" >&2; fail "case 3: rotate exited $STATUS"; }
[[ "$(posts_for bb-lapse)" == 0 ]] || soft "case 3: the leased login got $(posts_for bb-lapse) refreshes"
grep -q "skip: bb-lapse (leased)" <<< "$log" || soft "case 3: bb-lapse was not skipped as leased"
pass "case 3: the leased login was skipped as leased and got no refresh"

# --- Case 4: a failed renewal leaves the login out with its own alert ----------------
check_failed() { # label status refresh(yes|no) skip alert-pattern min-posts
  local label=$1 status=$2 refresh=$3 skip=$4 alert=$5 want=$6 got
  new_home "failed-$status-$refresh"
  [[ "$status" == 200 ]] || echo "$status" > "$FX/token/bb-lapse"
  write_login "$ROOT/bb-lapse" bb-lapse "$(lapse_soon)" "$refresh"
  run_cli profile rotate "${FLAGS[@]}"
  log="$(rotate_log)"
  echo "$label"
  show
  [[ $STATUS -eq 0 ]] || { cat "$WORK/stderr" >&2; fail "$label: rotate exited $STATUS"; }
  got="$(posts_for bb-lapse)"
  if [[ "$want" == 0 ]]; then
    [[ "$got" == 0 ]] || soft "$label: bb-lapse got $got refreshes, not 0"
  else
    [[ "$got" -ge 1 ]] || soft "$label: bb-lapse got no refresh"
  fi
  grep -q "skip: bb-lapse ($skip)" <<< "$log" || soft "$label: no 'skip: bb-lapse ($skip)' line"
  grep -Eq "ALERT: .*profile bb-lapse.*$alert" <<< "$log" || soft "$label: no alert naming bb-lapse and '$alert'"
  ! grep -Eq "ALERT: .*bb-lapse.*: token expired$" <<< "$log" || soft "$label: a bare token expired alert"
  ! grep -q "skip: cc-spare " <<< "$log" || soft "$label: cc-spare was not read"
  grep -q " swap $LIVE->cc-spare " <<< "$log" || soft "$label: the live login did not move to cc-spare"
  pass "$label"
}
check_failed "case 4a: the token server rejects the refresh" 400 yes "needs sign-in" "needs sign-in: identity read: refresh rejected" 1
check_failed "case 4b: the login has no refresh token" 200 no "needs sign-in" "needs sign-in: identity read: no refresh token" 0
# After a 503 the cycle's usage probe of the folder sends a refresh of its
# own, as it does on main, so this case asks for at least one POST.
check_failed "case 4c: the token server answers 503" 503 yes "no account" ": refresh (failed|not saved)$" 1

# --- Case 5: one watch process, a failed renewal, then the next cycle ---------------
# The fault was seen in a long-running `rotate watch`, so this case runs one
# watch process. Every login but `bb-lapse` is over the session threshold, so
# the live login has no target while `bb-lapse` is left out. The first cycle's
# renewal of `bb-lapse` fails (503). The token server then accepts the
# refresh. The next interval cycle, in the same process, renews `bb-lapse`,
# reads it and moves the live login to it, with no second alert. The watch is
# stopped by its own PID.
INTERVAL="${QA_WATCH_INTERVAL:-6}"
WATCH_PID=""
watch_stop() {
  [[ -z "$WATCH_PID" ]] || { kill "$WATCH_PID" 2>/dev/null || true; wait "$WATCH_PID" 2>/dev/null || true; }
  WATCH_PID=""
}
# Wait for a pattern in the rotate log, at most $2 seconds; the log is a local file.
log_wait() { # pattern seconds
  local end=$((SECONDS + $2))
  while (( SECONDS < end )); do
    rotate_log 2>/dev/null | grep -Eq -- "$1" && return 0
    kill -0 "$WATCH_PID" 2>/dev/null || return 1
    sleep 0.5
  done
  return 1
}
cycle_lines() { grep -c " cycle live=" <<< "$(rotate_log)" || true; }
new_home watch
write_usage aa-slow 96 60
write_usage cc-spare 96 60
write_usage dd-host 96 60
echo 503 > "$FX/token/bb-lapse"
write_login "$ROOT/bb-lapse" bb-lapse "$(lapse_soon)"
# No subshell: `env` replaces itself with the binary, so $! is the watch itself.
env -C "$WORK" -i \
  HOME="$QA_HOME" \
  PATH="$QA_BIN_DIR:/usr/bin:/bin" \
  TERM=dumb \
  TMPDIR="$WORK/tmp" \
  AMPLIHACK_SKIP_AUTO_INSTALL=1 \
  AMPLIHACK_TEST_HOME_GUARD=1 \
  AMPLIHACK_TEST_PROC_ROOT="$PROCT" \
  AMPLIHACK_PROFILE_USAGE_API_BASE="http://127.0.0.1:$PORT" \
  AMPLIHACK_PROFILE_USAGE_TOKEN_URL="http://127.0.0.1:$PORT/oauth/token" \
  AMPLIHACK_PROFILE_USAGE_PROBE=direct \
  "$BIN" profile rotate watch "${FLAGS[@]}" --interval "$INTERVAL" > "$WORK/stdout" 2> "$WORK/stderr" &
WATCH_PID=$!
echo "  $ amplihack profile rotate watch ${FLAGS[*]} --interval $INTERVAL   (pid <watch>)"
log_wait "skip: bb-lapse \(no account\)" 60 || soft "case 5: the first cycle did not leave bb-lapse out as no account"
first_posts="$(posts_for bb-lapse)"
echo "  token server now accepts the refresh; refresh POSTs so far: $(tr '\n' ' ' < "$FX/posts")"
rm -f -- "$FX/token/bb-lapse"
log_wait " swap $LIVE->bb-lapse " $((INTERVAL * 4 + 30)) || soft "case 5: no later cycle moved the live login to bb-lapse"
after_swap="$(cycle_lines)"
# One more cycle after the move: it sends no further refresh.
end=$((SECONDS + INTERVAL * 3 + 30))
while (( SECONDS < end )) && [[ "$(cycle_lines)" -le "$after_swap" ]]; do
  kill -0 "$WATCH_PID" 2>/dev/null || break
  sleep 0.5
done
kill -0 "$WATCH_PID" 2>/dev/null || soft "case 5: the watch process $WATCH_PID was gone before it was stopped"
self_pid="$(tr -dc 0-9 < "$ROOT/.auto-switch.d/rotate/rotate.pid" 2>/dev/null || true)"
watched="$WATCH_PID"
watch_stop
log="$(rotate_log)"
sed 's/^/  | /' <<< "$log"
echo "  refresh POSTs: $(tr '\n' ' ' < "$FX/posts")"
echo "  cycle lines: $(cycle_lines); rotate.pid names the one watch process, stopped by its PID: $([[ "$self_pid" == "$watched" ]] && echo yes || echo "no")"
[[ "$first_posts" -ge 1 ]] || soft "case 5: the first cycle sent no refresh for bb-lapse"
[[ "$(posts_for bb-lapse)" == $((first_posts + 1)) ]] \
  || soft "case 5: after the token server accepted, bb-lapse got $(( $(posts_for bb-lapse) - first_posts )) refreshes, not 1"
[[ "$(grep -c "ALERT: .*bb-lapse" <<< "$log" || true)" == 1 ]] || soft "case 5: not exactly one alert names bb-lapse"
! grep -Eq "ALERT: .*bb-lapse.*: token expired$" <<< "$log" || soft "case 5: a bare token expired alert"
[[ "$(grep -c "skip: bb-lapse " <<< "$log" || true)" == 1 ]] || soft "case 5: bb-lapse was skipped more than once"
grep -q " cycle live=.* bb-lapse:s=5%,w=5%" <<< "$log" || soft "case 5: no cycle line lists bb-lapse with a fresh reading"
[[ "$(live_token)" == "qa-bb-lapse" ]] || soft "case 5: ~/.claude holds $(live_token)"
[[ "$self_pid" == "$watched" ]] || soft "case 5: rotate.pid names $self_pid, not the watch process $watched"
pass "case 5: one watch process renewed bb-lapse in the next cycle after a failed renewal, read it and moved to it, with one alert"

# The fake claude is asked only `auth status`, by the sign-in end reads.
! grep -vx "auth status" "$WORK/claude-calls" 2>/dev/null || fail "claude was started for more than auth status"
[[ $FAILED -eq 0 ]] || fail "one or more cases failed"
echo "LAPSED_CANDIDATE_QA_PASSED"
