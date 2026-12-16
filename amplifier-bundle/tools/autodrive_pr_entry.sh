#!/usr/bin/env bash
# Issue #3931: the state of a resumed drive's pull request at entry.
#
# Used by autodrive-pr-entry (auto-drive-to-merge) and light-pr-entry
# (auto-drive-light). Prints one JSON object {"state": ..., "url": ...}.
# A state of CLOSED means closed and unmerged; both recipes then close the
# run as closed and skip every build, agent and goal-loop step, so a resumed
# run never builds the change again or opens a second pull request.
#
#   - A fresh run (no await_result) prints an empty state: nothing is read.
#   - A run woken by a question whose pr_end GitHub read as closed takes
#     that reading.
#   - Any other resumed run (a woken question, an answer, or a dead run
#     resumed with kind process-died) reads the pull request it names
#     (pr_url, else pr_number in repo_path) once with `gh pr view`. A dead
#     run carries no pr_end, so this read is what sees a pull request closed
#     by hand while the run was down. A resumed run that names no pull
#     request prints an empty state.
#   - A state that `gh` cannot read fails the step: a resumed run does not
#     build again on a guess, since the build preflight counts a closed pull
#     request as not found.
#
# Inputs (environment): RECIPE_VAR_await_result, RECIPE_VAR_pr_url,
# RECIPE_VAR_pr_number, RECIPE_VAR_repo_path.
set -uo pipefail

empty='{"state":"","url":""}'
awaited="${RECIPE_VAR_await_result:-}"
if [ -z "$awaited" ]; then
  printf '%s\n' "$empty"
  exit 0
fi

woke_closed="$(printf '%s' "$awaited" | jq -c '(if type == "string" then (fromjson? // .) else . end)
  | if type == "object" and .event == "occurred" and .kind == "question" and (.result | type) == "object"
       and .result.pr_end == "closed" and (.result.pr | type) == "string"
    then {state:"CLOSED", url:.result.pr} else empty end' 2>/dev/null)"
if [ -n "$woke_closed" ]; then
  printf '%s\n' "$woke_closed"
  exit 0
fi

url="${RECIPE_VAR_pr_url:-}"
number="${RECIPE_VAR_pr_number:-}"
dir="."
case "$url" in
  https://*/pull/[1-9]*) target="$url" ;;
  *)
    if [[ "$number" =~ ^[1-9][0-9]{0,9}$ ]]; then
      target="$number"
      dir="${RECIPE_VAR_repo_path:-.}"
    else
      printf '%s\n' "$empty"
      exit 0
    fi ;;
esac

if ! read_out="$(cd -- "$dir" && gh pr view "$target" --json state,url)"; then
  echo "ERROR: autodrive pr-entry: cannot read the state of pull request $target; a resumed run does not build again without it. Resume the run again once gh can read it." >&2
  exit 1
fi
state="$(printf '%s' "$read_out" | jq -r '.state // empty | strings | ascii_upcase' 2>/dev/null)"
read_url="$(printf '%s' "$read_out" | jq -r '.url // empty | strings' 2>/dev/null)"
case "$state" in
  OPEN|MERGED|CLOSED) ;;
  *)
    echo "ERROR: autodrive pr-entry: gh gave no state for pull request $target" >&2
    exit 1 ;;
esac
case "$read_url" in https://*) ;; *) read_url="" ;; esac
[ -n "$read_url" ] || case "$url" in https://*) read_url="$url" ;; esac
jq -cn --arg s "$state" --arg u "$read_url" '{state:$s, url:$u}'
