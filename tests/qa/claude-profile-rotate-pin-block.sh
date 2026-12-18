#!/usr/bin/env bash
# Issue #3981: a switch pin on a login with a standing block, under a real
# `rotate watch` process.
#
# On 1.2.406 a host was moved by hand with `profile switch`, which writes the
# rotation pin. Two minutes later that login met its organisation's spend
# limit and the rotator recorded the block. Every cycle then ended at
# `skip: held by switch` without measuring, and every session on the host
# stopped until `profile switch --none` was run by hand.
#
# This driver takes the harness of claude-profile-rotate-room.sh (the
# candidate binary, a temporary HOME, a fake `claude` and the loopback
# stand-in for the usage and profile endpoints) and runs two real
# `rotate watch` processes, each stopped with SIGTERM by the pid recorded
# when it started:
#
#   1. `profile switch login-ar` pins login-ar, and the ledger then records a
#      spend-limit block on it. The watch logs `skip: pin on login-ar not
#      followed: blocked until <time> (spend limit); ignored until then`,
#      moves ~/.claude off login-ar and never logs `held by switch`.
#      `rotate status`, read while the watch runs, does not say
#      `held by switch` and marks the hold line as not followed. The pin file
#      keeps its bytes and inode.
#   2. The block has ended. A second watch logs `held by switch to login-ar`,
#      moves nothing, and the pin file is unchanged.
#
# Needs socat and GNU `date -d` and `stat -c` (Linux). Runs locally and is not
# part of CI.
#
# Usage: AMPLIHACK_QA_BINARY=target/debug/amplihack bash tests/qa/claude-profile-rotate-pin-block.sh
set -euo pipefail

ROTATE_ROOM_QA_HARNESS_ONLY=1
# shellcheck source=claude-profile-rotate-room.sh
source "$(dirname "${BASH_SOURCE[0]}")/claude-profile-rotate-room.sh"
unset ROTATE_ROOM_QA_HARNESS_ONLY

# Every window resets after the cycle, so no stored reading counts as reset.
now=$(date +%s)
RESET_SESSION="$(rfc3339 $((now + 4 * 3600)))"
RESET_WEEK="$(rfc3339 $((now + 3 * 86400)))"
for row in "${FLEET[@]}"; do read -r who s w <<< "$row"; write_usage "$who" "$s" "$w"; done

# --- The pinned login meets its spend limit -------------------------------------------
# On 1.2.406 a host was moved by hand with `profile switch`, which writes the
# pin, and the login met its spend limit two minutes later. Every cycle then
# ended at `held by switch` and every session stopped until `switch --none`.
# Here a real `rotate watch` runs the cycle. It is stopped with SIGTERM by the
# pid this driver recorded.
write_usage "$LIVE" 100 67
write_usage login-al 0 41
write_usage login-ar 20 20
new_home pin-block
run_cli profile switch login-ar
[[ $STATUS -eq 0 ]] || { cat "$WORK/stderr" >&2; fail "pin-block: profile switch login-ar"; }
[[ "$(live_token)" == "qa-login-ar" ]] || fail "pin-block: the switch left ~/.claude holding $(live_token)"
pin="$ROOT/.auto-switch.d/rotate/pin"
[[ "$(cat "$pin")" == "login-ar" ]] || fail "pin-block: profile switch wrote no pin on login-ar"
write_block login-ar 120 3600 spend_limit
pin_bytes="$(od -An -c "$pin")"
pin_inode="$(stat -c %i "$pin")"
watch_cycle() { # label: starts a watch, waits for one cycle's end line, stops it
  local log_file="$ROOT/.auto-switch.d/rotate/rotate.log" lines=0 i
  [[ ! -f "$log_file" ]] || lines=$(wc -l < "$log_file")
  (cd "$WORK" && exec env -i HOME="$QA_HOME" PATH="$QA_BIN_DIR:/usr/bin:/bin" TERM=dumb \
    TMPDIR="$WORK/tmp" AMPLIHACK_SKIP_AUTO_INSTALL=1 AMPLIHACK_TEST_HOME_GUARD=1 \
    AMPLIHACK_PROFILE_USAGE_API_BASE="http://127.0.0.1:$PORT" \
    AMPLIHACK_PROFILE_USAGE_TOKEN_URL="http://127.0.0.1:$PORT/oauth/token" \
    AMPLIHACK_PROFILE_USAGE_PROBE="$PROBE_MODE" \
    "$BIN" profile rotate watch "${FLAGS[@]}" --interval 3600) \
    > "$WORK/watch.out" 2> "$WORK/watch.err" &
  STANDIN_PID=$!
  for ((i = 0; i < 120; i++)); do
    if [[ -f "$log_file" ]] && tail -n +$((lines + 1)) "$log_file" \
        | grep -qE " (swap [^ ]+->|stay|ALERT: |skip: held by switch)"; then
      break
    fi
    kill -0 "$STANDIN_PID" 2>/dev/null \
      || { cat "$WORK/watch.err" >&2; fail "pin-block ($1): rotate watch exited before its first cycle"; }
    sleep 1
  done
  ((i < 120)) || { cat "$log_file" >&2; fail "pin-block ($1): rotate watch ended no cycle in 120 seconds"; }
  # Status beside the running watch, as an operator would read it.
  run_cli profile rotate status
  cp "$WORK/stdout" "$WORK/status.$1"
  kill -TERM "$STANDIN_PID" 2>/dev/null || true
  wait "$STANDIN_PID" 2>/dev/null || true
  STANDIN_PID=""
  tail -n +$((lines + 1)) "$log_file" > "$WORK/watch-log.$1"
}
watch_cycle blocked
blocked_log="$(cat "$WORK/watch-log.blocked")"
grep -qE "skip: pin on login-ar not followed: blocked until [0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}Z \(spend limit\); ignored until then" <<< "$blocked_log" \
  || { echo "$blocked_log" >&2; fail "pin-block: the watch did not log that the pin on login-ar is not followed"; }
! grep -q "held by switch" <<< "$blocked_log" \
  || { echo "$blocked_log" >&2; fail "pin-block: the watch logged held by switch while login-ar was blocked"; }
grep -qE " swap login-ar->[a-z-]+ " <<< "$blocked_log" \
  || { echo "$blocked_log" >&2; fail "pin-block: the watch did not move off the blocked login-ar"; }
moved_to="$(live_token)"
[[ "$moved_to" != "qa-login-ar" ]] || fail "pin-block: ~/.claude still holds the blocked login-ar"
! grep -q "held by switch" "$WORK/status.blocked" \
  || { cat "$WORK/status.blocked" >&2; fail "pin-block: rotate status says held by switch while the pin is not followed"; }
grep -q "^ *hold: login-ar (.*not followed while" "$WORK/status.blocked" \
  || { cat "$WORK/status.blocked" >&2; fail "pin-block: the status hold line does not say the pin is not followed"; }
[[ "$(od -An -c "$pin")" == "$pin_bytes" && "$(stat -c %i "$pin")" == "$pin_inode" ]] \
  || fail "pin-block: the watch changed the pin file"
echo "PASS: pin-block: a rotate watch does not follow a pin on a blocked login, moves to ${moved_to#qa-}, and keeps the pin"
evidence ' (skip: pin|swap|reject: login-ar)' <<< "$blocked_log"
evidence '(on overflow:|hold:)' < "$WORK/status.blocked"

# The block has ended: the pin holds again and the watch moves nothing.
write_block login-ar 7200 -60 spend_limit
watch_cycle ended
ended_log="$(cat "$WORK/watch-log.ended")"
grep -q "skip: held by switch to login-ar" <<< "$ended_log" \
  || { echo "$ended_log" >&2; fail "pin-block: after the block ended the pin did not hold"; }
! grep -qE " swap [^ ]+->" <<< "$ended_log" \
  || { echo "$ended_log" >&2; fail "pin-block: the watch moved after the block ended"; }
[[ "$(live_token)" == "$moved_to" ]] || fail "pin-block: ~/.claude changed to $(live_token) after the block ended"
[[ "$(od -An -c "$pin")" == "$pin_bytes" && "$(stat -c %i "$pin")" == "$pin_inode" ]] \
  || fail "pin-block: the second watch changed the pin file"
echo "PASS: pin-block: once the block has ended a rotate watch holds the pin again and moves nothing"
evidence ' (skip: held|swap)' <<< "$ended_log"

# Each cycle runs `claude auth status` for sign-in end times (issue #3750).
# Any other start of `claude` is a failure.
others="$(grep -vx 'auth status' "$WORK/claude-calls" 2>/dev/null || true)"
[[ -z "$others" ]] || fail "claude was started: $others"
echo "ROTATE_PIN_BLOCK_QA_PASSED"
