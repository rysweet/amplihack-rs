#!/usr/bin/env bash
# Issue #3981: a switch pin on a login that has just met its limit, under a
# real `rotate watch` process.
#
# On 1.2.406 a host was moved by hand with `profile switch`, which writes the
# rotation pin. Two minutes later that login met its organisation's spend
# limit. Every cycle then ended at `skip: held by switch` without measuring,
# and every session on the host stopped until `profile switch --none` was run
# by hand.
#
# This driver takes the harness of claude-profile-rotate-room.sh (the
# candidate binary, a temporary HOME, a fake `claude` and the loopback
# stand-in for the usage and profile endpoints) and runs two real
# `rotate watch` processes, each stopped with SIGTERM by the pid recorded
# when it started:
#
#   1. `profile switch login-ar` pins login-ar. A session on it then stops at
#      its spend limit, and `profile note-limit login-ar` hands the stop to
#      the next rotate cycle as one hand-off file (issue #3997), as the
#      `limit-resume` hook runs it. The watch logs `skip: pin on login-ar not
#      followed: login-ar has no room (spend limit this cycle)` and one
#      `limit: login login-ar hit its spend limit; no room this cycle` line,
#      moves ~/.claude off login-ar, removes the hand-off and never logs
#      `held by switch`. `rotate status`, read while the watch runs, says
#      the pin holds a live login other than login-ar. The pin file keeps
#      its bytes and inode.
#   2. The event was counted for that cycle only. A second watch logs `held
#      by switch to login-ar`, moves nothing, and the pin file is unchanged.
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
# Here the stop is handed on by `profile note-limit`, the stop text on
# standard input, and a real `rotate watch` runs the cycle that reads it. It
# is stopped with SIGTERM by the pid this driver recorded.
write_usage "$LIVE" 100 67
write_usage login-al 0 41
write_usage login-ar 20 20
new_home pin-block
run_cli profile switch login-ar
[[ $STATUS -eq 0 ]] || { cat "$WORK/stderr" >&2; fail "pin-block: profile switch login-ar"; }
[[ "$(live_token)" == "qa-login-ar" ]] || fail "pin-block: the switch left ~/.claude holding $(live_token)"
pin="$ROOT/.auto-switch.d/rotate/pin"
[[ "$(cat "$pin")" == "login-ar" ]] || fail "pin-block: profile switch wrote no pin on login-ar"
printf '%s\n' "You've hit your org's monthly spend limit · run /usage-credits to raise it, or visit claude.ai/admin-settings/usage" \
  > "$WORK/stop.txt"
run_cli profile note-limit login-ar < "$WORK/stop.txt"
[[ $STATUS -eq 0 ]] || { cat "$WORK/stderr" >&2; fail "pin-block: profile note-limit login-ar exited $STATUS"; }
[[ "$(handoffs_waiting)" == "1" ]] || fail "pin-block: note-limit left $(handoffs_waiting) hand-offs, not 1"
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
watch_cycle limited
limited_log="$(cat "$WORK/watch-log.limited")"
grep -qF "skip: pin on login-ar not followed: login-ar has no room (spend limit this cycle)" <<< "$limited_log" \
  || { echo "$limited_log" >&2; fail "pin-block: the watch did not log that the pin on login-ar is not followed"; }
limits="$(grep -c " limit: login login-ar hit its spend limit; no room this cycle$" <<< "$limited_log" || true)"
[[ "$limits" == "1" ]] \
  || { echo "$limited_log" >&2; fail "pin-block: expected one 'limit: login login-ar hit its spend limit; no room this cycle' line, found $limits"; }
! grep -q "held by switch" <<< "$limited_log" \
  || { echo "$limited_log" >&2; fail "pin-block: the watch logged held by switch in the cycle that read login-ar's spend limit"; }
grep -qE " swap login-ar->[a-z-]+ " <<< "$limited_log" \
  || { echo "$limited_log" >&2; fail "pin-block: the watch did not move off login-ar"; }
moved_to="$(live_token)"
[[ "$moved_to" != "qa-login-ar" ]] || fail "pin-block: ~/.claude still holds login-ar"
[[ "$(handoffs_waiting)" == "0" ]] || fail "pin-block: the watch left the hand-off in place"
! grep -q "held by switch" "$WORK/status.limited" \
  || { cat "$WORK/status.limited" >&2; fail "pin-block: rotate status says held by switch"; }
grep -qF "hold: login-ar (holding live login ${moved_to#qa-}, not login-ar)" "$WORK/status.limited" \
  || { cat "$WORK/status.limited" >&2; fail "pin-block: the status hold line does not name the live login the pin now holds"; }
[[ "$(od -An -c "$pin")" == "$pin_bytes" && "$(stat -c %i "$pin")" == "$pin_inode" ]] \
  || fail "pin-block: the watch changed the pin file"
echo "PASS: pin-block: a rotate watch does not follow a pin on a login that has just met its spend limit, moves to ${moved_to#qa-}, and keeps the pin"
evidence ' (skip: pin|limit:|swap|reject: login-ar)' <<< "$limited_log"
evidence '(on overflow:|hold:)' < "$WORK/status.limited"

# The event counted for one cycle: the pin holds again and the watch moves nothing.
watch_cycle next
next_log="$(cat "$WORK/watch-log.next")"
grep -q "skip: held by switch to login-ar" <<< "$next_log" \
  || { echo "$next_log" >&2; fail "pin-block: after the cycle that read the event the pin did not hold"; }
! grep -qE " swap [^ ]+->" <<< "$next_log" \
  || { echo "$next_log" >&2; fail "pin-block: the watch moved after the cycle that read the event"; }
! grep -q " limit: " <<< "$next_log" \
  || { echo "$next_log" >&2; fail "pin-block: the second watch counted the spend limit again"; }
[[ "$(live_token)" == "$moved_to" ]] || fail "pin-block: ~/.claude changed to $(live_token) in the second watch"
[[ "$(od -An -c "$pin")" == "$pin_bytes" && "$(stat -c %i "$pin")" == "$pin_inode" ]] \
  || fail "pin-block: the second watch changed the pin file"
echo "PASS: pin-block: in the next cycle a rotate watch holds the pin again and moves nothing"
evidence ' (skip: held|swap)' <<< "$next_log"

# Each cycle runs `claude auth status` for sign-in end times (issue #3750).
# Any other start of `claude` is a failure.
others="$(grep -vx 'auth status' "$WORK/claude-calls" 2>/dev/null || true)"
[[ -z "$others" ]] || fail "claude was started: $others"
echo "ROTATE_PIN_BLOCK_QA_PASSED"
