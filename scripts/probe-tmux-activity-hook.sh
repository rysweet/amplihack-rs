#!/usr/bin/env bash
# Issue #3777: does tmux's activity hook give one event per screen, so that
# `move-resume` could take the account-change menu and its confirm screen
# as separate steps? This probe answers that with stand-in output in a
# private tmux server; it needs no Claude Code and no logins.
#
# For each case it starts a private server with two windows, `cur` (the
# session's current window) and `bg`, sets `monitor-activity on` and a
# global `alert-activity` hook that appends the window's name to a file,
# then prints four bursts of output one second apart in each window and
# counts how often the hook ran. Cases: detached or attached (a client
# under `script(1)`), with `activity-action` at its default `other` or at
# `any`.
#
# Result on tmux 3.7b (recorded in docs/reference/profile-command.md,
# "Login-move resume"): in a detached session each window's hook ran at
# most once for the four bursts; with a client attached it ran per burst
# only for the window the client shows and only with `activity-action
# any`, and never for the other window.
#
# Usage: scripts/probe-tmux-activity-hook.sh
# Only the private servers this script starts are ever stopped.
set -euo pipefail

command -v tmux >/dev/null || { echo "tmux is not installed" >&2; exit 2; }
command -v script >/dev/null || { echo "script(1) is not installed" >&2; exit 2; }

# A Unix socket path is limited to about 100 bytes, so not under $TMPDIR.
dir=$(mktemp -d /tmp/tmux-probe.XXXXXX)
trap 'rm -rf -- "$dir"' EXIT

run_case() {
    local mode=$1 action=$2
    local sock="$dir/$mode-$action" fired="$dir/fired-$mode-$action"
    local client=""
    t() { env -u TMUX tmux -S "$sock" "$@"; }
    t -f /dev/null new-session -d -s probe -n cur -x 100 -y 30 'sleep 600'
    t new-window -d -t probe: -n bg 'sleep 600'
    t set -g monitor-activity on
    t set -g activity-action "$action"
    t set-hook -g alert-activity "run-shell 'echo #{window_name} >> $fired'"
    if [ "$mode" = attached ]; then
        script -qfc "env -u TMUX TERM=xterm-256color tmux -S $sock attach -t probe" /dev/null \
            </dev/null >/dev/null 2>&1 &
        client=$!
        sleep 1
    fi
    sleep 1
    : >"$fired"
    # shellcheck disable=SC2016 # $i is for the pane's own shell
    t respawn-pane -k -t probe:cur 'sh -c "for i in 1 2 3 4; do sleep 1; echo cur\$i; done; sleep 60"'
    # shellcheck disable=SC2016
    t respawn-pane -k -t probe:bg 'sh -c "for i in 1 2 3 4; do sleep 1; echo bg\$i; done; sleep 60"'
    sleep 6
    local cur bg clients
    cur=$(grep -cx cur "$fired" || true)
    bg=$(grep -cx bg "$fired" || true)
    clients=$(t list-clients | wc -l)
    printf '%-8s activity-action=%-5s clients=%s  hook runs for 4 bursts: cur=%s bg=%s\n' \
        "$mode" "$action" "$clients" "$cur" "$bg"
    env -u TMUX tmux -S "$sock" kill-server
    if [ -n "$client" ]; then kill "$client" 2>/dev/null || true; fi
}

tmux -V
for mode in detached attached; do
    for action in other any; do
        run_case "$mode" "$action"
    done
done
