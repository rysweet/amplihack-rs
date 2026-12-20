#!/usr/bin/env bash
# Issue #3988: outside-in acceptance test of the built binary.
#
# One real `amplihack profile rotate watch` process runs against a temporary
# HOME, a fake `claude`, a stand-in process table (AMPLIHACK_TEST_PROC_ROOT)
# and a loopback stand-in for the usage, profile and token endpoints
# (`socat`, bound to 127.0.0.1 only). No real login, no network, no real
# profile root. The stand-in process table holds three stand-in sessions: one
# on the host folder (~/.claude), one on the folder of `reserve`, the named
# credit fallback, and one on the folder of `spare`, a plan login.
#
# The steps, each with what a reader of each path reads:
#   1. Fallback taken. No plan login has room; the watch moves onto
#      `reserve` while a session runs on its folder. The host path holds the
#      credit login and reserve's folder holds a link to it.
#   2. Renewal on the profile side. A stand-in of the agent CLI's writer
#      writes a temporary file in reserve's folder and renames it over the
#      sign-in path, which replaces the link. The next cycle puts it back:
#      the newer login goes to the host path and the link is made again.
#   3. Renewal on the host side. The same writer in ~/.claude. The reader of
#      reserve's folder reads it at once through the link; no put back.
#   4. Renew ahead. The host login is due within the rotator's lead. The next
#      cycle renews it at the stand-in token endpoint, ahead of the agent
#      CLI's window; both readers read the renewed login.
#   5. Move away onto a plan login with a session. spare has room again and
#      a session runs on its folder. The watch moves off `reserve` onto
#      spare: reserve's folder holds its own login again, the host path holds
#      spare's login, and spare's folder holds the recorded link (issue
#      #3988, widened: every move in leaves the link, and no profile is
#      skipped for a running session).
#   6. Renewal on spare's side, then the put back, as in step 2.
#   7. The watch exits while spare's link stands; its log says so.
#   8. `rotate status` with the link and no rotator says the renewal ahead
#      needs a running rotator.
#   9. A hand switch onto reserve with no watch and autostart off leaves the
#      link and says on stderr that a rotator is needed.
#  10. A hand switch onto spare with no watch and autostart on starts the
#      rotator by the launch's route; `rotate stop` ends it, and its log
#      says the link stands. These commands run with auto-switch on,
#      without the test guard and with the host's process table, in the
#      scratch HOME.
#
# With QA_NO_LINK=1 the script runs a different case instead: the profile
# root is a scratch folder under /dev/shm (another file system than the host
# folder), named by AMPLIHACK_CLAUDE_PROFILE_ROOT, so no link can be made. It records what the watch
# does there with sessions on reserve's and spare's folders, for the
# maintainer's open decision, and stops after that step.
#
# Needs socat (Linux). Runs locally and is not part of CI.
#
# Usage: AMPLIHACK_QA_BINARY=target/debug/amplihack \
#        bash tests/qa/issue-3988-credit-link.sh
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
# Seconds after a cycle line for the cycle to finish its work.
SETTLE="${QA_SETTLE_SECS:-4}"

SOCAT_PID=""
DRAIN_PID=""
WATCH_PID=""
WORK=""
SHM=""
cleanup() {
  [[ -z "$WATCH_PID" ]] || kill "$WATCH_PID" 2>/dev/null || true
  [[ -z "$DRAIN_PID" ]] || kill "$DRAIN_PID" 2>/dev/null || true
  [[ -z "$SOCAT_PID" ]] || kill "$SOCAT_PID" 2>/dev/null || true
  wait 2>/dev/null || true
  if [[ -z "${QA_KEEP:-}" && -n "$WORK" && "$WORK" == "${TMPDIR:-/tmp}"/credit-link-qa.* && -d "$WORK" ]]; then
    rm -rf -- "$WORK"
  fi
  if [[ -n "$SHM" && "$SHM" == /dev/shm/credit-link-qa.* && -d "$SHM" ]]; then
    rm -rf -- "$SHM"
  fi
}
trap cleanup EXIT
WORK="$(mktemp -d "${TMPDIR:-/tmp}/credit-link-qa.XXXXXX")"
[[ "$WORK" =~ ^[A-Za-z0-9._/-]+$ ]] || fail "unsuitable scratch folder name: $WORK"

FX="$WORK/fx"
QA_BIN_DIR="$WORK/bin"
mkdir -p "$FX/usage" "$FX/profile" "$QA_BIN_DIR" "$WORK/tmp"
chmod 700 "$WORK/tmp"
: > "$FX/token-posts"

cat > "$QA_BIN_DIR/claude" <<CLAUDE
#!/usr/bin/env bash
if [[ "\${1:-}" == "--version" ]]; then echo "2.1.319 (Claude Code)"; exit 0; fi
printf '%s\n' "\$*" >> "$WORK/claude-calls"
exit 1
CLAUDE
chmod +x "$QA_BIN_DIR/claude"

# --- The stand-in endpoints ------------------------------------------------------
# GET /api/oauth/usage and /api/oauth/profile answer for a bearer token
# `qa-<name>` from $FX/usage/<name>.json and $FX/profile/<name>.json.
# POST /oauth/token answers a refresh token `rt-<name>[-<tag>]` with the
# access token `qa-<name>`, eight hours of life and the refresh token
# `rt-<name>-rotator<n>`; each request is logged to $FX/token-posts.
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
length=0
count=0
while IFS= read -r -t 10 -n 4096 header; do
  header=${header%$'\r'}
  [[ -n "$header" ]] || break
  lower=$(printf '%s' "${header%%:*}" | tr '[:upper:]' '[:lower:]')
  [[ "$lower" != authorization ]] || auth=${header#*: }
  [[ "$lower" != content-length ]] || length=${header#*: }
  count=$((count + 1))
  [[ $count -lt 64 ]] || exit 0
done
read -r method path _ <<< "$request"
path=${path%%\?*}
if [[ "$method" == "POST" && "$path" == "/oauth/token" ]]; then
  [[ "$length" =~ ^[0-9]{1,4}$ ]] || { reply "400 Bad Request" '{"error":"invalid_request"}'; exit 0; }
  body=""
  [[ "$length" -eq 0 ]] || IFS= read -r -t 10 -N "$length" body || true
  rt=$(printf '%s' "$body" | sed -n 's/.*"refresh_token":"\([^"]*\)".*/\1/p')
  if [[ ! "$rt" =~ ^rt-([a-z0-9]+)(-[a-z0-9-]+)?$ ]]; then
    reply "400 Bad Request" '{"error":"invalid_grant"}'; exit 0
  fi
  name=${BASH_REMATCH[1]}
  n=$(( $(wc -l < "$FIX/token-posts") + 1 ))
  printf '%s\n' "$rt" >> "$FIX/token-posts"
  reply "200 OK" "$(printf '{"access_token":"qa-%s","expires_in":28800,"refresh_token":"rt-%s-rotator%s","token_type":"Bearer"}' "$name" "$name" "$n")"
  exit 0
fi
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
RESET_SESSION="$(date -u -d '+3 hours' +%Y-%m-%dT%H:00:00+00:00)"
RESET_WEEK="$(date -u -d '+3 days' +%Y-%m-%dT09:00:00+00:00)"
FAR=4102444800000
write_usage() { # name session week [week reset]
  printf '{"five_hour":{"utilization":%s,"resets_at":"%s"},"seven_day":{"utilization":%s,"resets_at":"%s"}}' \
    "$2" "$RESET_SESSION" "$3" "${4:-$RESET_WEEK}" > "$FX/usage/$1.json.tmp"
  mv "$FX/usage/$1.json.tmp" "$FX/usage/$1.json"
}
write_profile() { # name
  printf '{"account":{"uuid":"u-%s","email":"%s@example.invalid"},"organization":{"uuid":"org-a"}}' \
    "$1" "$1" > "$FX/profile/$1.json"
}
login_body() { # name refresh-token expiresAt
  printf '{"claudeAiOauth":{"accessToken":"qa-%s","expiresAt":%s,"refreshToken":"%s"}}' "$1" "$3" "$2"
}
write_login() { # directory name
  mkdir -p "$1"
  login_body "$2" "rt-$2" "$FAR" > "$1/.credentials.json"
  chmod 600 "$1/.credentials.json"
  printf '{"oauthAccount":{"accountUuid":"u-%s","emailAddress":"%s@example.invalid","organizationUuid":"org-a"}}' \
    "$2" "$2" > "$1/.claude.json"
  chmod 600 "$1/.claude.json"
}
# A stand-in of the agent CLI's writer: a temporary file beside the sign-in
# path, then a rename over it. A link at that path is replaced.
agent_write() { # folder name refresh-token expiresAt
  local tmp="$1/.credentials.json.tmp.$$.$RANDOM"
  ( umask 077; login_body "$2" "$3" "$4" > "$tmp" )
  mv -T -- "$tmp" "$1/.credentials.json"
}

PROCT="$WORK/tmp/proc"
FAKE_PID=4194305
stand_in_session() { # pid, then the environ entries
  local pid=$1 dir
  shift
  dir="$PROCT/$pid"
  mkdir -m 700 "$dir"
  printf 'claude\0' > "$dir/cmdline"
  printf 'Name:\tclaude\nState:\tS (sleeping)\nUid:\t%s\t%s\t%s\t%s\n' "$(id -u)" "$(id -u)" "$(id -u)" "$(id -u)" > "$dir/status"
  : > "$dir/environ"
  for kv in "$@"; do printf '%s\0' "$kv" >> "$dir/environ"; done
  chmod 600 "$dir/cmdline" "$dir/status" "$dir/environ"
}
new_table() { # an empty stand-in process table
  rm -rf -- "$PROCT"
  mkdir -p "$PROCT/self"
  chmod 700 "$PROCT" "$PROCT/self"
  printf 'HOME=/stand-in\0' > "$PROCT/self/environ"
}

QA_HOME="$WORK/home"
ROOT="$QA_HOME/.amplihack/claude-profiles"
ROOT_ENV=""
if [[ "${QA_NO_LINK:-}" == 1 ]]; then
  SHM="$(mktemp -d /dev/shm/credit-link-qa.XXXXXX)"
  chmod 700 "$SHM"
  ROOT="$SHM/claude-profiles"
  ROOT_ENV="AMPLIHACK_CLAUDE_PROFILE_ROOT=$ROOT"
fi
HOST="$QA_HOME/.claude"
cli_env() { # the environment every amplihack run gets
  echo HOME="$QA_HOME" PATH="$QA_BIN_DIR:/usr/bin:/bin" TERM=dumb TMPDIR="$WORK/tmp" \
    AMPLIHACK_SKIP_AUTO_INSTALL=1 AMPLIHACK_TEST_HOME_GUARD=1 \
    AMPLIHACK_TEST_PROC_ROOT="$PROCT" \
    AMPLIHACK_PROFILE_USAGE_API_BASE="http://127.0.0.1:$PORT" \
    AMPLIHACK_PROFILE_USAGE_TOKEN_URL="http://127.0.0.1:$PORT/oauth/token" \
    AMPLIHACK_PROFILE_USAGE_PROBE=direct "$ROOT_ENV"
}
run_cli() { # args; stdout to $WORK/stdout, stderr to $WORK/stderr, status in $STATUS
  set +e
  # shellcheck disable=SC2046
  (cd "$WORK" && env -i $(cli_env) "$BIN" "$@") > "$WORK/stdout" 2> "$WORK/stderr"
  STATUS=$?
  set -e
}
must() { run_cli "$@"; [[ $STATUS -eq 0 ]] || { cat "$WORK/stderr" >&2; fail "$*"; }; }

# --- What each reader reads ----------------------------------------------------
field() { tr -d ' \n' < "$1" 2>/dev/null | sed -n "s/.*\"$2\":\"\{0,1\}\([^\",}]*\).*/\1/p"; }
# The path itself (link or file, not followed) and what a reader that
# follows links, as the agent CLI does, reads there.
read_path() { # path
  local kind="file"
  [[ -L "$1" ]] && kind="link"
  [[ -e "$1" || -L "$1" ]] || { echo "missing"; return; }
  echo "$kind refresh=$(field "$1" refreshToken) inode=$(stat -L -c %i "$1")"
}
host_reads() { field "$HOST/.credentials.json" refreshToken; }
reserve_reads() { field "$ROOT/reserve/.credentials.json" refreshToken; }
reserve_kind() { if [[ -L "$ROOT/reserve/.credentials.json" ]]; then echo link; else echo file; fi; }
link_target() { readlink "$ROOT/reserve/.credentials.json" 2>/dev/null || true; }
readers() { # label
  echo "  [$1]"
  echo "    host session reads ~/.claude/.credentials.json:   $(read_path "$HOST/.credentials.json")"
  echo "    reserve session reads <reserve>/.credentials.json: $(read_path "$ROOT/reserve/.credentials.json")"
  [[ ! -L "$ROOT/reserve/.credentials.json" ]] || {
    if [[ "$(link_target)" == "$HOST/.credentials.json" ]]; then
      echo "    <reserve>/.credentials.json -> the host sign-in path"
    else
      echo "    <reserve>/.credentials.json -> another path"
    fi
  }
  echo "    spare session reads <spare>/.credentials.json:     $(read_path "$ROOT/spare/.credentials.json")"
  [[ ! -L "$ROOT/spare/.credentials.json" ]] || {
    if [[ "$(readlink "$ROOT/spare/.credentials.json")" == "$HOST/.credentials.json" ]]; then
      echo "    <spare>/.credentials.json -> the host sign-in path"
    else
      echo "    <spare>/.credentials.json -> another path"
    fi
  }
  echo "    link record: $(record_names)"
}
record_names() { # the profile the link record names, or absent
  local r="$ROOT/.auto-switch.d/rotate/credit-link.json"
  [[ -f "$r" ]] || { echo absent; return; }
  echo "names $(field "$r" profile)"
}
no_temporary_names() {
  local d
  for d in "$HOST" "$ROOT/reserve" "$ROOT/spare" "$ROOT/live"; do
    [[ -d "$d" ]] || continue
    if compgen -G "$d/.credentials.json.amplihack-*" > /dev/null \
       || compgen -G "$d/.credentials.json.tmp.*" > /dev/null; then
      soft "a temporary name is left in $(basename "$d")"
    fi
  done
}
link_stands() { # step
  [[ "$(reserve_kind)" == link ]] || soft "$1: reserve's sign-in path is not a link"
  [[ "$(link_target)" == "$HOST/.credentials.json" ]] || soft "$1: the link does not name the host sign-in path"
  [[ -f "$ROOT/.auto-switch.d/rotate/credit-link.json" ]] || soft "$1: no link record"
  [[ "$(host_reads)" == "$(reserve_reads)" ]] || soft "$1: the two readers read different logins"
}

# --- The log ---------------------------------------------------------------------
LOG="$ROOT/.auto-switch.d/rotate/rotate.log"
LOG_MARK=0
mark_log() { LOG_MARK=0; [[ ! -f "$LOG" ]] || LOG_MARK=$(wc -l < "$LOG"); }
since_mark() { [[ -f "$LOG" ]] && tail -n "+$((LOG_MARK + 1))" "$LOG" || true; }
all_cycles() { local n; n=$(grep -c " cycle live=" "$LOG" 2>/dev/null || true); echo "${n:-0}"; }
show_since() { since_mark | grep -v 'sessions archive' | sed 's/^/  | /' || true; }
# Waits until one more cycle line than now is in the log, then the settle.
next_cycle() { # step
  local seen end
  seen=$(all_cycles)
  end=$((SECONDS + INTERVAL * 3 + 30))
  while (( SECONDS < end )); do
    if [[ "$(all_cycles)" -gt "$seen" ]]; then sleep "$SETTLE"; return 0; fi
    kill -0 "$WATCH_PID" 2>/dev/null || { soft "$1: the watch exited"; return 1; }
    sleep 0.3
  done
  soft "$1: no cycle line"
  return 1
}
wait_for_line() { # pattern step
  local end=$((SECONDS + INTERVAL * 4 + 30))
  while (( SECONDS < end )); do
    since_mark | grep -q -- "$1" && { sleep "$SETTLE"; return 0; }
    kill -0 "$WATCH_PID" 2>/dev/null || { soft "$2: the watch exited"; return 1; }
    sleep 0.3
  done
  soft "$2: no line matching '$1'"
  return 1
}

# --- Setup -----------------------------------------------------------------------
new_table
mkdir -p "$HOST"
chmod 700 "$QA_HOME" "$HOST"
write_login "$HOST" start
mv "$HOST/.claude.json" "$QA_HOME/.claude.json"
for who in live spare reserve start; do write_profile "$who"; done
for who in live spare reserve; do
  must profile add "$who"
  write_login "$ROOT/$who" "$who"
done
for who in live spare reserve; do must profile seed-record "$who" --write; done
if [[ "${QA_NO_LINK:-}" == 1 ]]; then
  # Every swap is refused across file systems, on main as on this branch, so
  # the live login is put in place by hand.
  write_login "$HOST" live
  mv "$HOST/.claude.json" "$QA_HOME/.claude.json"
  run_cli profile remove default-original --yes
else
  must profile switch live
  must profile switch --none
  must profile remove default-original --yes
fi
[[ "$(field "$HOST/.credentials.json" accessToken)" == "qa-live" ]] || fail "the setup left ~/.claude without the live login"
mkdir -p "$ROOT/.auto-switch.d"
chmod 700 "$ROOT/.auto-switch.d"
if [[ "${QA_NO_LINK:-}" == 1 ]]; then
  [[ "$(stat -c %d "$HOST")" != "$(stat -c %d "$ROOT/reserve")" ]] \
    || fail "the scratch profile root is on the host folder's file system"
else
  [[ "$(stat -c %d "$HOST")" == "$(stat -c %d "$ROOT/reserve")" ]] \
    || fail "the host folder and the profile root are on different file systems"
fi

# The two stand-in sessions: one on the host folder, one on reserve's folder.
stand_in_session "$FAKE_PID" "HOME=$QA_HOME"
stand_in_session "$((FAKE_PID + 1))" "HOME=$QA_HOME" "CLAUDE_CONFIG_DIR=$ROOT/reserve"
stand_in_session "$((FAKE_PID + 2))" "HOME=$QA_HOME" "CLAUDE_CONFIG_DIR=$ROOT/spare"
echo "stand-in sessions: one on ~/.claude, one on <reserve>, one on <spare> (CLAUDE_CONFIG_DIR)"

# No plan login has room: live and spare have their week spent. A login
# with its week spent is not read again before its week resets, so spare's
# week resets a few minutes from now; step 5 waits for that reset.
SPARE_RESET_SECS="${QA_SPARE_RESET_SECS:-150}"
SPARE_RESET_AT=$(( $(date +%s) + SPARE_RESET_SECS ))
write_usage live 40 100
write_usage spare 0 100 "$(date -u -d "@$SPARE_RESET_AT" +%Y-%m-%dT%H:%M:%S+00:00)"
write_usage reserve 0 100
mark_log

if [[ "${QA_NO_LINK:-}" == 1 ]]; then
  # --- The case with no link possible ------------------------------------------
  echo "== no link possible: the profile root is on another file system"
  readers "before the watch"
  # shellcheck disable=SC2046
  env -C "$WORK" -i $(cli_env) "$BIN" profile rotate watch --interval "$INTERVAL" \
    --week-at 100 --credit-fallback reserve > "$WORK/watch.out" 2> "$WORK/watch.err" &
  WATCH_PID=$!
  echo "  $ amplihack profile rotate watch --interval $INTERVAL --week-at 100 --credit-fallback reserve   (pid <watch>)"
  next_cycle "no link" || true
  next_cycle "no link" || true
  show_since
  readers "after two cycles"
  since_mark | grep -q "credit link: not used for reserve: different file systems" \
    || soft "no link: no 'credit link: not used for reserve: different file systems' line"
  [[ ! -L "$ROOT/reserve/.credentials.json" && ! -L "$ROOT/spare/.credentials.json" ]] \
    || soft "no link: a link was made across file systems"
  [[ ! -f "$ROOT/.auto-switch.d/rotate/credit-link.json" ]] || soft "no link: a link record was written"
  since_mark | grep -q "credit login reserve through the default pointer" \
    || soft "no link: the named fallback did not take the pointer route"
  no_temporary_names
  must profile rotate status
  sed 's/^/  status: /' "$WORK/stdout" | grep -i "credit\|pointer\|live\|skip" || true
  kill "$WATCH_PID" 2>/dev/null || true
  wait "$WATCH_PID" 2>/dev/null || true
  WATCH_PID=""
  [[ $FAILED -eq 0 ]] || fail "the no-link case failed"
  pass "no link: the watch made no link across file systems and logged why"
  echo "CREDIT_LINK_NO_LINK_QA_PASSED"
  exit 0
fi

# --- Step 1: the fallback taken with a session on its folder -------------------
echo "== step 1: the fallback taken with a session on its folder"
readers "before the watch"
# shellcheck disable=SC2046
env -C "$WORK" -i $(cli_env) "$BIN" profile rotate watch --interval "$INTERVAL" \
  --week-at 100 --credit-fallback reserve > "$WORK/watch.out" 2> "$WORK/watch.err" &
WATCH_PID=$!
echo "  $ amplihack profile rotate watch --interval $INTERVAL --week-at 100 --credit-fallback reserve   (pid <watch>)"
wait_for_line " swap live->reserve" "step 1" || true
show_since
readers "after the move in"
since_mark | grep -q "credit link: reserve folder links to the host sign-in" \
  || soft "step 1: no 'credit link: reserve folder links to the host sign-in' line"
! since_mark | grep -q "reserve.*session running" || soft "step 1: reserve was skipped as session running"
[[ "$(host_reads)" == "rt-reserve" ]] || soft "step 1: the host reads $(host_reads), not the credit login"
link_stands "step 1"
[[ "$(field "$ROOT/spare/.credentials.json" refreshToken)" == "rt-spare" ]] || soft "step 1: spare's folder changed"
[[ "$(field "$ROOT/live/.credentials.json" refreshToken)" == "rt-live" ]] || soft "step 1: the outgoing plan login is not in live's folder"
no_temporary_names
must profile rotate status
grep -q "credit link: reserve folder links to the host sign-in" "$WORK/stdout" \
  || soft "step 1: rotate status does not show the link"
grep "credit link" "$WORK/stdout" | sed 's/^/  status: /' || true
pass "step 1: the watch took the credit fallback with a session on its folder; both readers read one file"

# --- Step 2: a renewal on the profile side, then the put back ------------------
echo "== step 2: a renewal by the session on reserve's folder"
mark_log
agent_write "$ROOT/reserve" reserve rt-reserve-profile1 "$FAR"
readers "after the profile-side write, before the next cycle"
[[ "$(reserve_kind)" == file ]] || soft "step 2: the stand-in writer did not replace the link"
[[ "$(reserve_reads)" == "rt-reserve-profile1" ]] || soft "step 2: reserve's reader does not read its write"
echo "  the host reader reads $(host_reads) until the put back"
next_cycle "step 2" || true
since_mark | grep -q "credit link: put back reserve link after a write in its folder" || {
  next_cycle "step 2" || true
}
show_since
readers "after the next cycle"
since_mark | grep -q "credit link: put back reserve link after a write in its folder" \
  || soft "step 2: no put back line"
[[ "$(host_reads)" == "rt-reserve-profile1" ]] || soft "step 2: the host reads $(host_reads), not the newer login"
link_stands "step 2"
no_temporary_names
pass "step 2: the newer login from reserve's folder went to the host path and the link was made again"

# --- Step 3: a renewal on the host side -----------------------------------------
echo "== step 3: a renewal by the session on the host folder"
mark_log
agent_write "$HOST" reserve rt-reserve-host1 "$FAR"
readers "after the host-side write, before the next cycle"
[[ "$(reserve_reads)" == "rt-reserve-host1" ]] || soft "step 3: reserve's reader does not read the host write through the link"
link_stands "step 3"
next_cycle "step 3" || true
show_since
readers "after the next cycle"
! since_mark | grep -q "credit link: put back" || soft "step 3: a put back after a host-side write"
[[ "$(host_reads)" == "rt-reserve-host1" ]] || soft "step 3: the host login changed"
link_stands "step 3"
pass "step 3: a host-side write reached reserve's reader at once, with no put back"

# --- Step 4: the rotator renews ahead of the agent CLI's window ----------------
echo "== step 4: the host login due within the rotator's lead"
mark_log
due=$(( ($(date +%s) + 600) * 1000 ))
agent_write "$HOST" reserve rt-reserve-host2 "$due"
readers "the host login expires in 10 minutes"
posts_before=$(wc -l < "$FX/token-posts")
next_cycle "step 4" || true
[[ "$(wc -l < "$FX/token-posts")" -gt "$posts_before" ]] || next_cycle "step 4" || true
show_since
readers "after the next cycle"
echo "  token requests: $(tail -n "+$((posts_before + 1))" "$FX/token-posts" | tr '\n' ' ')"
grep -qx "rt-reserve-host2" <(tail -n "+$((posts_before + 1))" "$FX/token-posts") \
  || soft "step 4: no renewal was sent for the host login"
[[ "$(host_reads)" == rt-reserve-rotator* ]] || soft "step 4: the host reads $(host_reads), not the renewed login"
exp="$(field "$HOST/.credentials.json" expiresAt)"
[[ "$exp" =~ ^[0-9]+$ && "$exp" -gt "$due" ]] || soft "step 4: expiresAt did not move on"
link_stands "step 4"
no_temporary_names
pass "step 4: the rotator renewed the host login ahead of the agent CLI's window; both readers read it"

# --- Step 5: the move away ------------------------------------------------------
echo "== step 5: spare's week resets and it has room again; a session runs on spare's folder"
mark_log
renewed="$(host_reads)"
write_usage spare 0 10
left=$(( SPARE_RESET_AT - $(date +%s) ))
(( left <= 0 )) || { echo "  waiting ${left} s for spare's week to reset"; sleep "$left"; }
wait_for_line " swap reserve->spare" "step 5" || true
show_since
readers "after the move away"
since_mark | grep -q "credit link: ended for reserve" || soft "step 5: no 'credit link: ended for reserve' line"
[[ "$(reserve_kind)" == file ]] || soft "step 5: reserve's sign-in path is not a plain file"
[[ "$(reserve_reads)" == "$renewed" ]] || soft "step 5: reserve's folder reads $(reserve_reads), not the renewed credit login"
[[ "$(host_reads)" == "rt-spare" ]] || soft "step 5: the host reads $(host_reads), not spare"
[[ "$(stat -c %h "$ROOT/reserve/.credentials.json")" == 1 ]] || soft "step 5: reserve's login has more than one name"
! since_mark | grep -q "spare.*session running\|skip: spare" || soft "step 5: spare was skipped for its session"
since_mark | grep -q "credit link: spare folder links to the host sign-in" \
  || soft "step 5: no 'credit link: spare folder links to the host sign-in' line"
[[ -L "$ROOT/spare/.credentials.json" ]] || soft "step 5: spare's sign-in path is not a link"
[[ "$(readlink "$ROOT/spare/.credentials.json")" == "$HOST/.credentials.json" ]] \
  || soft "step 5: spare's link does not name the host sign-in path"
[[ "$(record_names)" == "names spare" ]] || soft "step 5: the link record $(record_names), not spare"
[[ "$(field "$ROOT/spare/.credentials.json" refreshToken)" == "$(host_reads)" ]] \
  || soft "step 5: the spare session and the host session read different logins"
no_temporary_names
pass "step 5: the watch moved off the fallback onto spare with a session on its folder; reserve holds its renewed login, the host holds spare, spare's folder links to it"

# --- Step 6: a renewal on spare's side, then the put back ----------------------
echo "== step 6: a renewal by the session on spare's folder"
mark_log
agent_write "$ROOT/spare" spare rt-spare-profile1 "$FAR"
readers "after the write in spare's folder, before the next cycle"
[[ ! -L "$ROOT/spare/.credentials.json" ]] || soft "step 6: the stand-in writer did not replace the link"
echo "  the host reader reads $(host_reads) until the put back"
next_cycle "step 6" || true
since_mark | grep -q "credit link: put back spare link after a write in its folder" || {
  next_cycle "step 6" || true
}
show_since
readers "after the next cycle"
since_mark | grep -q "credit link: put back spare link after a write in its folder" \
  || soft "step 6: no put back line for spare"
[[ "$(host_reads)" == "rt-spare-profile1" ]] || soft "step 6: the host reads $(host_reads), not the newer login"
[[ -L "$ROOT/spare/.credentials.json" ]] || soft "step 6: the link was not made again"
[[ "$(field "$ROOT/spare/.credentials.json" refreshToken)" == "rt-spare-profile1" ]] \
  || soft "step 6: spare's reader does not read the newer login"
no_temporary_names
pass "step 6: the newer login from spare's folder went to the host path and spare's link was made again"

# --- Step 7: the watch exits while spare's link stands -------------------------
echo "== step 7: the watch exits while spare's link stands"
mark_log
kill "$WATCH_PID" 2>/dev/null || true
wait "$WATCH_PID" 2>/dev/null || true
WATCH_PID=""
show_since
NEEDS_TAIL="link's renewal ahead needs a running rotator, and none is running; 'amplihack profile rotate start' starts one"
since_mark | grep -qF "credit link: the rotator stopped while the spare link stands; its renewal ahead waits for the next rotator" \
  || soft "step 7: no line in the log for a watch that exits while the link stands"
[[ -L "$ROOT/spare/.credentials.json" ]] || soft "step 7: the link did not stay"
pass "step 7: the watch logged that it stopped while spare's link stands; the link stays"

# --- Step 8: rotate status with the link and no rotator ------------------------
echo "== step 8: rotate status while the link stands and no rotator runs"
must profile rotate status
sed 's/^/  status: /' "$WORK/stdout" | grep -i "credit link\|^  status: rotate:\|running" || true
grep -qF "credit link: spare folder links to the host sign-in" "$WORK/stdout" \
  || soft "step 8: no 'credit link:' line in rotate status"
grep -qF "credit link: the spare $NEEDS_TAIL" "$WORK/stdout" \
  || soft "step 8: rotate status does not say the link needs a running rotator"
pass "step 8: rotate status says the link's renewal ahead needs a running rotator"

# --- Step 9: a hand switch leaving a link, no watch, autostart off -------------
echo "== step 9: profile switch reserve with no watch running and autostart off"
write_usage reserve 0 10
mark_log
set +e
# shellcheck disable=SC2046
(cd "$WORK" && env -i $(cli_env) AMPLIHACK_ROTATE_AUTOSTART=0 "$BIN" profile switch reserve) \
  > "$WORK/stdout" 2> "$WORK/stderr"
STATUS=$?
set -e
echo "  $ AMPLIHACK_ROTATE_AUTOSTART=0 amplihack profile switch reserve   (exit $STATUS)"
sed 's/^/  stdout: /' "$WORK/stdout"
grep "credit link\|rotator" "$WORK/stderr" | sed 's/^/  stderr: /' || true
[[ $STATUS -eq 0 ]] || soft "step 9: the switch failed"
[[ -L "$ROOT/reserve/.credentials.json" ]] || soft "step 9: reserve's sign-in path is not a link"
[[ "$(record_names)" == "names reserve" ]] || soft "step 9: the link record $(record_names), not reserve"
grep -qF "warning: credit link: the reserve $NEEDS_TAIL" "$WORK/stderr" \
  || soft "step 9: the switch did not say on stderr that the link needs a running rotator"
! grep -q "started Claude login rotator" "$WORK/stderr" || soft "step 9: a rotator was started with autostart off"
must profile rotate status
grep -qF "credit link: the reserve $NEEDS_TAIL" "$WORK/stdout" \
  || soft "step 9: rotate status does not say the link needs a running rotator"
no_temporary_names
pass "step 9: with autostart off the switch left reserve's link and said on stderr that its renewal ahead needs a running rotator"

# --- Step 10: a hand switch leaving a link, no watch, autostart on -------------
# The autostart route refuses to start a rotator from a test process, so this
# one command runs without the test guard and with the host's process table
# (the rotator's own liveness check reads it), with auto-switch on, which
# the launch's route requires. HOME is still the scratch one.
echo "== step 10: profile switch spare with no watch running and autostart on"
write_usage spare 0 10
mark_log
real_env() { cli_env | tr ' ' '\n' | grep -v '^AMPLIHACK_TEST_HOME_GUARD=\|^AMPLIHACK_TEST_PROC_ROOT=' | tr '\n' ' '; echo AMPLIHACK_CLAUDE_AUTO_SWITCH=1; }
set +e
# shellcheck disable=SC2046
(cd "$WORK" && env -i $(real_env) AMPLIHACK_ROTATE_AUTOSTART=1 "$BIN" profile switch spare) \
  > "$WORK/stdout" 2> "$WORK/stderr"
STATUS=$?
set -e
echo "  $ AMPLIHACK_CLAUDE_AUTO_SWITCH=1 AMPLIHACK_ROTATE_AUTOSTART=1 amplihack profile switch spare   (exit $STATUS)"
sed 's/^/  stdout: /' "$WORK/stdout"
grep "credit link\|rotator" "$WORK/stderr" | sed -E 's/pid [0-9]+/pid <rotator>/; s/^/  stderr: /' || true
[[ $STATUS -eq 0 ]] || soft "step 10: the switch failed"
grep "autostart" "$ROOT/.auto-switch.d/rotate/rotate.err" 2>/dev/null | sed -E 's/pid [0-9]+/pid <rotator>/; s/exe [^ ]+/exe <binary>/; s/^/  rotate.err: /' || true
[[ -L "$ROOT/spare/.credentials.json" ]] || soft "step 10: spare's sign-in path is not a link"
grep -q "amplihack: started Claude login rotator (pid [0-9]*)" "$WORK/stderr" \
  || soft "step 10: the switch did not start the rotator"
! grep -q "renewal ahead needs a running rotator" "$WORK/stderr" || soft "step 10: the switch warned although it started a rotator"
! grep -q "has not recorded that it honours the switch hold" "$WORK/stderr" \
  || soft "step 10: the switch warned about the hold of the rotator it had just started"
set +e
# shellcheck disable=SC2046
(cd "$WORK" && env -i $(real_env) "$BIN" profile rotate status) > "$WORK/stdout" 2> "$WORK/stderr"
set -e
sed -E 's/pid [0-9]+/pid <rotator>/; s/^/  status: /' "$WORK/stdout" | grep -i "^  status: rotate:\|^  status: autostart\|credit link" || true
grep -q "^rotate: running" "$WORK/stdout" || soft "step 10: rotate status does not show the started rotator running"
! grep -q "renewal ahead needs a running rotator" "$WORK/stdout" || soft "step 10: rotate status says none is running"
# shellcheck disable=SC2046
(cd "$WORK" && env -i $(real_env) "$BIN" profile rotate stop) > "$WORK/stdout" 2> "$WORK/stderr" \
  || soft "step 10: rotate stop failed: $(cat "$WORK/stderr")"
since_mark | grep -qF "credit link: the rotator stopped while the spare link stands; its renewal ahead waits for the next rotator" \
  || soft "step 10: the started rotator did not log its exit while the link stands"
no_temporary_names
pass "step 10: with autostart on the switch started the rotator by the launch's route; rotate stop ended it and its log says the link stands"

[[ ! -s "$WORK/watch.err" ]] || sed 's/^/  watch stderr: /' "$WORK/watch.err" | head -20
# While the link stands the live profile is still detected from the ledger:
# the recorded link is not a login of its own in reserve's folder.
! grep -q "changed while profile" "$WORK/watch.err" \
  || soft "the watch did not detect the linked fallback as live"

[[ $FAILED -eq 0 ]] || fail "one or more steps failed"
echo "CREDIT_LINK_QA_PASSED"
