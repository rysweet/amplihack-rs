#!/usr/bin/env bash
# autodrive_goal_pause.sh: issue #3931. Sourced by autodrive_goal_loop.sh and
# autodrive_goal_turn.sh. It turns an end of the goal loop that leaves the pull
# request open into a pause: `amplihack recipe await` writes the run's pause
# record (await.json) and exits 86, and every layer above passes 86 up. No
# process stays behind, so a paused run spends no tokens and no CPU, and
# `amplihack recipe resume <run_id>` starts the same run again once its event
# has happened. Nothing here sleeps, sets a timer or polls.
#
#   goal_pause_run_dir             prints the run folder when the run can be
#                                  resumed: the goal is the drive goal
#                                  (autodrive_pr_goal.sh), AMPLIHACK_RUN_DIR is a private
#                                  folder whose run.json names the recipe and
#                                  which holds resume-context.json (written by
#                                  the drive's resume-context step). Else 1,
#                                  with the reason in GOAL_PAUSE_ERR.
#   goal_pause_await <kind> <params> <owner> <question> <target> <state> <mark> <out> [<if_answered>]
#                                  runs `recipe await` once; its exit is the
#                                  return (0 the event has happened, 86 paused,
#                                  anything else an error). stdout goes to <out>.
#                                  With <if_answered> = 1 it passes
#                                  --pause-if-answered: an answer already
#                                  there still pauses (86), and `recipe
#                                  resume` starts the run again at once.
#   goal_pause_end <rc> <state> <td> <mark> <merge_allowed>
#                                  (the loop's finish) prints the exit the
#                                  driver ends with. An open-PR end becomes a
#                                  `question` pause (86), also when its answer
#                                  is already there. A drive end that cannot
#                                  pause is recorded as pause_failed and ends
#                                  non-zero. 79 keeps its code and
#                                  leaves a record; stopped and orphaned
#                                  write none. merged and closed
#                                  run close-run (merge-cleanup); a ready that
#                                  cannot merge closes as a hand-off. A failed
#                                  close-run is recorded as close_failed and
#                                  pauses on a `question` (86), or ends non-zero
#                                  where the run cannot pause. paused and a
#                                  goal's own final word stand.
#   goal_pause_wait_owner <td> <owner> <question> <target> <mark>
#                                  (the turn's wait-owner) pauses on a
#                                  `question` instead of a blocking wait when
#                                  the run can be resumed. Returns 86 when it
#                                  paused, 0 when guidance has already come,
#                                  and 1 when it cannot pause (the caller then
#                                  waits as before).
#   passed_up <rc> <who>           (the loop) 79, 75 and 86 end the run at
#                                  once with their own code.
# docs/reference/await-answer.md is the specification.

GOAL_PAUSE_EXIT=86
GOAL_PAUSE_OWNER="the operator who started this run"

# Only the drive goal (auto-drive-to-merge, auto-drive-light) pauses and
# closes its run. The build loop of default-workflow shares this driver and
# keeps its own ends: its caller reads them (#3427).
goal_pause_drive() {
  local tool="${GOAL_TOOL:-${AUTODRIVE_GOAL_TOOL:-}}"
  [ "${tool##*/}" = autodrive_pr_goal.sh ]
}

goal_pause_run_dir() {
  local d="${AMPLIHACK_RUN_DIR:-}" recipe
  GOAL_PAUSE_ERR="the goal is not the drive goal"
  goal_pause_drive || return 1
  GOAL_PAUSE_ERR="AMPLIHACK_RUN_DIR is not an absolute path"
  case "$d" in /*) ;; *) return 1 ;; esac
  d="${d%/}"
  GOAL_PAUSE_ERR="the run folder $d is not a private folder of this user"
  [ -d "$d" ] && [ ! -L "$d" ] && [ -O "$d" ] || return 1
  GOAL_PAUSE_ERR="the run folder holds no resume-context.json of this user (recipe run could not save the run's inputs)"
  [ -f "$d/resume-context.json" ] && [ ! -L "$d/resume-context.json" ] && [ -O "$d/resume-context.json" ] || return 1
  GOAL_PAUSE_ERR="the run folder holds no run.json"
  [ -f "$d/run.json" ] && [ ! -L "$d/run.json" ] || return 1
  recipe="$(jq -r '.recipe // empty | strings' "$d/run.json" 2>/dev/null)"
  GOAL_PAUSE_ERR="run.json names no recipe"
  [ -n "$recipe" ] || return 1
  GOAL_PAUSE_ERR=""
  printf '%s\n' "$d"
}

goal_pause_await() {
  local kind="$1" params="$2" owner="$3" question="$4" target="$5" state="$6" mark="$7" out="$8" if_answered="${9:-}" d
  d="$(goal_pause_run_dir)" || return 1
  case "$target" in https://*) ;; *) target="" ;; esac
  # The recipe, its working folder and its inputs come from the run folder.
  "${AMPLIHACK_BIN:-amplihack}" recipe await --kind "$kind" --params "$params" --run-dir "$d" --step goal-loop \
    ${state:+--autodrive-state-dir "$state"} ${target:+--target "$target"} ${owner:+--owner "$owner"} \
    ${question:+--question "$question"} ${mark:+--guidance-mark "$mark"} \
    ${if_answered:+--pause-if-answered} > "$out" 2> "$out.err"
}

# The question of an end: the turn's own args when the agent gave them, else
# the end's detail.
goal_pause_question() { # <td> <detail> -> owner<TAB>question
  local td="$1" detail="$2" owner="" question=""
  if [ -n "$td" ] && [ -f "$td/decision.json" ] && [ ! -L "$td/decision.json" ]; then
    owner="$(jq -r '.args.owner // empty | strings' "$td/decision.json" 2>/dev/null | tr -d '\t\n\r' | head -c 200)"
    question="$(jq -r '(.args.decision // .args.question // empty) | strings' "$td/decision.json" 2>/dev/null | tr -d '\t\n\r' | head -c 1000)"
  fi
  [ -n "$question" ] || question="$(printf '%s' "$detail" | tr -d '\t\n\r' | head -c 1000)"
  [ -n "$question" ] || question="whether the run should go on"
  printf '%s\t%s\n' "${owner:-$GOAL_PAUSE_OWNER}" "$question"
}

# The pull request (or guidance target) of a turn: its reading's guidance
# target, else the pull request URL it read. Only an https URL is kept. When
# the turn names none (the first final reading of a loop process has no turn
# folder), the state folder's last reading that names one gives it.
goal_pause_reading_target() { # <td>
  local td="$1" t=""
  [ -n "$td" ] && [ -f "$td/reading.json" ] && [ ! -L "$td/reading.json" ] \
    && t="$(jq -r '(.goal.guidance_target // .goal.pr.url // .goal.prs.own.url // empty) | strings' "$td/reading.json" 2>/dev/null | head -n 1)"
  case "$t" in https://*) printf '%s\n' "$t" ;; *) printf '\n' ;; esac
}
goal_pause_target() { # <td> [<state>]
  local td="$1" state="${2:-}" t d last=""
  t="$(goal_pause_reading_target "$td")"
  if [ -z "$t" ] && [ -n "$state" ] && [ -d "$state/turns" ] && [ ! -L "$state/turns" ]; then
    for d in "$state"/turns/*/; do
      [ -d "$d" ] || continue
      t="$(goal_pause_reading_target "${d%/}")"
      [ -z "$t" ] || last="$t"
    done
    t="$last"
  fi
  printf '%s\n' "$t"
}

# A `question` pause: the record, then 86. Any other exit of `recipe await`
# is returned as it is. <if_answered> = 1 pauses also when the answer is
# already there (see goal_pause_await). <pr_end> = 0 leaves out pr_end, so
# only the operator's answer wakes the run.
goal_pause_question_await() { # <owner> <question> <target> <state> <mark> <scratch dir> [<if_answered>] [<pr_end>]
  local owner="$1" question="$2" target="$3" state="$4" mark="$5" dir="$6" if_answered="${7:-}" pr_end="${8:-1}" params out rc
  # A drive's pull request merged or closed by hand also answers it (pr_end).
  params="$(jq -cn --arg q "$question" --arg o "$owner" --arg t "$target" --arg e "$pr_end" '{question:$q, owner:$o} + (if $t == "" then {} else {target:$t} end)
    + (if $e == "1" and ($t | test("^https://github\\.com/[^/]+/[^/]+/pull/[0-9]+/?$")) then {pr_end:$t} else {} end)')"
  out="$(mktemp "$dir/.await.XXXXXX")" || return 1
  goal_pause_await question "$params" "$owner" "$question" "$target" "$state" "$mark" "$out" "$if_answered"; rc=$?
  # The tail: the reason `recipe await` failed comes last.
  GOAL_PAUSE_ERR="$(tr '\n\r' '  ' < "$out.err" 2>/dev/null | tail -c 300)"
  GOAL_PAUSE_OUT="$(head -c 4096 "$out" 2>/dev/null)"
  rm -f -- "$out" "$out.err"
  return "$rc"
}

# The merge-cleanup stage (#3931): `amplihack recipe close-run` for the run
# this loop is a step of. It records what it did in loop-end.json under
# `closed`. A loop with no run folder (a test, a bare call) closes nothing.
# Returns 0 when the run closed or there is nothing to close, and 1 when
# close-run failed: loop-end.json then holds `close_failed` (outcome, exit,
# the tail of its stderr) and the caller must not end as though it closed.
goal_close_run() { # <merged|closed|handoff> <state> <td>
  local outcome="$1" state="$2" td="$3" d="${AMPLIHACK_RUN_DIR:-}" target out="" rc=1 err=""
  goal_pause_drive || return 0
  case "$d" in /*) ;; *) return 0 ;; esac
  d="${d%/}"
  [ -d "$d" ] && [ ! -L "$d" ] && [ -O "$d" ] && [ -f "$d/run.json" ] || return 0
  target="$(goal_pause_target "$td" "$state")"
  out="$(mktemp "$state/.close.XXXXXX")" || { rc=1; err="cannot make a scratch file in the state folder"; }
  if [ -n "$out" ]; then
    "${AMPLIHACK_BIN:-amplihack}" recipe close-run "${d##*/}" --outcome "$outcome" ${target:+--pr "$target"} --json > "$out" 2> "$out.err"; rc=$?
    # The tail: notices come first, the reason close-run failed comes last.
    err="$(tr '\n\r' '  ' < "$out.err" 2>/dev/null | tail -c 300)"
  fi
  if [ "$rc" -eq 0 ]; then
    jq -c --arg o "$outcome" --slurpfile e "$out" '. + {closed:{outcome:$o, removed:($e[0].entry.removed // [] | length), kept:($e[0].entry.skipped // [] | length)}}' \
      "$state/loop-end.json" > "$state/.loop-end.closed" 2>/dev/null && mv -f -- "$state/.loop-end.closed" "$state/loop-end.json" \
      || printf 'auto-drive goal loop: WARNING: could not add closed to %s/loop-end.json; the run did close\n' "$state" >&2
    printf 'auto-drive goal loop: the run closed as %s (cleanup-record.json in its run folder)\n' "$outcome" >&2
  else
    jq -c --arg o "$outcome" --argjson x "$rc" --arg e "$err" '. + {close_failed:{outcome:$o, exit:$x, stderr_tail:$e}}' \
      "$state/loop-end.json" > "$state/.loop-end.close-failed" 2>/dev/null && mv -f -- "$state/.loop-end.close-failed" "$state/loop-end.json" \
      || printf 'auto-drive goal loop: WARNING: could not add close_failed to %s/loop-end.json\n' "$state" >&2
    printf 'auto-drive goal loop: ERROR: recipe close-run %s failed (exit %s: %s); the run did not close\n' "$outcome" "$rc" "$err" >&2
  fi
  [ -z "$out" ] || rm -f -- "$out" "$out.err"
  [ "$rc" -eq 0 ]
}

# Marks loop-end.json paused on a `question`. The end word stays: it says why
# the run stopped. `paused` says that it is paused and how it resumes, and
# `answered` that the answer was already there, so a resume goes on at once.
# A failed write is said on stderr: the pause itself stands.
goal_pause_mark() { # <state>
  local answered=false
  [ "$(printf '%s' "${GOAL_PAUSE_OUT:-}" | jq -r '.occurred // false' 2>/dev/null)" = true ] && answered=true
  if jq -c --argjson a "$answered" '. + {paused:{kind:"question", exit:86, answered:$a, resume:"amplihack recipe resume"}}' "$1/loop-end.json" > "$1/.loop-end.paused" 2>/dev/null \
    && mv -f -- "$1/.loop-end.paused" "$1/loop-end.json"; then
    return 0
  fi
  printf 'auto-drive goal loop: WARNING: the run paused, but paused could not be added to %s/loop-end.json\n' "$1" >&2
  return 1
}

# Adds <key>: {end, exit, stderr_tail} or {end, owner, question, result} to
# loop-end.json, so an end that could not pause, or whose answer had already
# come, leaves evidence the report and the operator can read. <arc> is
# `null` when `recipe await` never ran (the run folder cannot pause). A
# write that fails is said on stderr, with the evidence it would have held,
# and returns 1.
goal_pause_record() { # <state> <key> <end> <arc> <owner> <question>
  local state="$1" key="$2" end="$3" arc="$4" owner="$5" question="$6" entry=""
  case "$key" in
    pause_failed)
      entry="$(jq -cn --arg e "$end" --argjson x "$arc" --arg t "${GOAL_PAUSE_ERR:-}" '{end:$e, exit:$x, stderr_tail:$t}')" ;;
    guidance_waiting)
      entry="$(jq -cn --arg e "$end" --arg o "$owner" --arg q "$question" --arg r "${GOAL_PAUSE_OUT:-}" \
        '{end:$e, owner:$o, question:$q, result:(($r | try fromjson catch $r) | if type == "object" then (.result // .) else . end),
          resume:"no pause record: read the answer, then start a new drive for the pull request"}')" ;;
    *) entry="" ;;
  esac
  if [ -n "$entry" ] \
    && jq -c --arg k "$key" --argjson v "$entry" '. + {($k):$v}' "$state/loop-end.json" > "$state/.loop-end.$key" 2>/dev/null \
    && mv -f -- "$state/.loop-end.$key" "$state/loop-end.json"; then
    return 0
  fi
  rm -f -- "$state/.loop-end.$key"
  printf 'auto-drive goal loop: ERROR: could not write %s to %s/loop-end.json; the report will not show it (%s end, recipe await exit %s: %s)\n' \
    "$key" "$state" "$end" "$arc" "${GOAL_PAUSE_ERR:-}" >&2
  return 1
}

# An end whose merge-cleanup stage failed. The run did not reach its end, so
# it does not end as one: it pauses on a `question` for the operator (86).
# What close-run removed before it failed is in its stderr; the run record
# stays open, and the worktree or branch may still be there. Where the run
# cannot pause, it ends non-zero (the loop's own code, or 1 for a 0).
goal_close_failed_end() { # <rc> <outcome> <state> <td> <mark>
  local rc="$1" outcome="$2" state="$3" td="$4" mark="$5" fallback="$1" run_id question target arc
  [ "$fallback" -ne 0 ] || fallback=1
  if ! goal_pause_run_dir >/dev/null; then
    # close_failed is in loop-end.json already; say why it could not pause.
    goal_pause_drive && goal_pause_record "$state" pause_failed "$outcome" null "" ""
    printf '%s\n' "$fallback"; return 0
  fi
  run_id="${AMPLIHACK_RUN_DIR%/}"; run_id="${run_id##*/}"
  question="The $outcome end of this run could not close it: recipe close-run failed (see close_failed in loop-end.json). The run record is still open, and its worktree or branch may still be there. Fix the cause and run: amplihack recipe close-run $run_id --outcome $outcome"
  target="$(goal_pause_target "$td" "$state")"
  goal_pause_question_await "$GOAL_PAUSE_OWNER" "$question" "$target" "$state" "$mark" "$state" 1 0; arc=$?
  if [ "$arc" -eq "$GOAL_PAUSE_EXIT" ]; then
    goal_pause_mark "$state"
    printf 'auto-drive goal loop: the run paused for %s: its %s end could not close it\n' "$GOAL_PAUSE_OWNER" "$outcome" >&2
    printf '%s\n' "$GOAL_PAUSE_EXIT"
  else
    # close_failed is already in loop-end.json; a failed pause adds its own
    # evidence beside it.
    [ "$arc" -eq 0 ] || goal_pause_record "$state" pause_failed "$outcome" "$arc" "" ""
    printf 'auto-drive goal loop: WARNING: the failed close of the %s end could not pause (recipe await exit %s: %s); it ends with exit %s\n' \
      "$outcome" "$arc" "$GOAL_PAUSE_ERR" "$fallback" >&2
    printf '%s\n' "$fallback"
  fi
}

goal_pause_end() {
  local rc="$1" state="$2" td="$3" mark="$4" merge_allowed="$5" end detail qo owner question target arc fallback
  [ -n "$state" ] && [ -f "$state/loop-end.json" ] && [ ! -L "$state/loop-end.json" ] || { printf '%s\n' "$rc"; return 0; }
  end="$(jq -r '.end // empty | strings' "$state/loop-end.json" 2>/dev/null)"
  # An end that already paused (a wait-owner turn, say) is not paused again.
  ! jq -e '.paused | type == "object"' "$state/loop-end.json" >/dev/null 2>&1 || { printf '%s\n' "$rc"; return 0; }
  # Only the shared ends that leave the pull request open pause. A word of
  # the goal's own (from its final reading) is the goal's end and stands.
  # `ready` pauses only where the goal can merge and merging is allowed: a
  # build goal's ready, or a no-merge ready, is the merge-ready hand-off.
  case "$end" in
    handoff|failed|usage_limit|refused) ;;
    # A signal stop (exit 129, 130 or 143) is the operator's stop, and an
    # orphaned loop lost the run above it: neither writes a record, so a
    # stopped run is not listed as waiting and a dead run resumes by the
    # dead-run path. The agent's `stop` action (exit 0) pauses on a question.
    stopped) case "$rc" in 129|130|143) printf '%s\n' "$rc"; return 0 ;; esac ;;
    orphaned) printf '%s\n' "$rc"; return 0 ;;
    # merged and closed run the merge-cleanup stage: worktree, branch and
    # run record closed. A ready that cannot merge is the merge-ready
    # hand-off: recorded and closed, with nothing removed.
    # A close that fails is not that end: goal_close_failed_end.
    merged|closed) if goal_close_run "$end" "$state" "$td"; then printf '%s\n' "$rc"
                   else goal_close_failed_end "$rc" "$end" "$state" "$td" "$mark"; fi
                   return 0 ;;
    ready) if [ "$merge_allowed" != true ] || case " ${ACTIONS:-} " in *" merge "*) false ;; *) true ;; esac; then
             if goal_close_run handoff "$state" "$td"; then printf '%s\n' "$rc"
             else goal_close_failed_end "$rc" handoff "$state" "$td" "$mark"; fi
             return 0
           fi ;;
    *) printf '%s\n' "$rc"; return 0 ;;
  esac
  # The fallback when the run does not pause: the pull request is still
  # open, so that is not a success. A 0 becomes 1, and loop-end.json says why.
  fallback="$rc"; [ "$fallback" -ne 0 ] || fallback=1
  if ! goal_pause_run_dir >/dev/null; then
    # The default-workflow build loop shares this driver and keeps its own
    # ends (#3427). A drive end that cannot pause is no success.
    goal_pause_drive || { printf '%s\n' "$rc"; return 0; }
    goal_pause_record "$state" pause_failed "$end" null "" ""
    printf 'auto-drive goal loop: ERROR: the %s end could not pause: %s (pause_failed in loop-end.json); it ends with exit %s\n' \
      "$end" "$GOAL_PAUSE_ERR" "$fallback" >&2
    printf '%s\n' "$fallback"; return 0
  fi
  detail="$(jq -r '.detail // empty | strings' "$state/loop-end.json" 2>/dev/null)"
  qo="$(goal_pause_question "$td" "$detail")"; owner="${qo%%$'\t'*}"; question="${qo#*$'\t'}"
  target="$(goal_pause_target "$td" "$state")"
  # The answer may already be there: it came after the loop's last reading,
  # so no turn read it. The run pauses all the same (--pause-if-answered),
  # and `recipe resume` starts it again at once with the answer, so the run
  # keeps its context.
  goal_pause_question_await "$owner" "$question" "$target" "$state" "$mark" "$state" 1; arc=$?
  if [ "$arc" -eq "$GOAL_PAUSE_EXIT" ]; then
    goal_pause_mark "$state"
    if [ "$(printf '%s' "${GOAL_PAUSE_OUT:-}" | jq -r '.occurred // false' 2>/dev/null)" = true ]; then
      printf 'auto-drive goal loop: the run paused for %s (%s); its answer is already there, so amplihack recipe resume starts it again now\n' "$owner" "$end" >&2
    else
      printf 'auto-drive goal loop: the run paused for %s (%s): amplihack recipe resume starts it again\n' "$owner" "$end" >&2
    fi
    # 79 keeps its code: the record lets `recipe resume` start the run again.
    case "$rc" in 79|75) printf '%s\n' "$rc" ;; *) printf '%s\n' "$GOAL_PAUSE_EXIT" ;; esac
    return 0
  fi
  # The run did not pause, and the pull request is still open. Neither case
  # is a success: a 0 becomes 1, and loop-end.json says why.
  if [ "$arc" -eq 0 ]; then
    # Only an `amplihack` that ignores --pause-if-answered gets here: the
    # answer is kept in loop-end.json (guidance_waiting), so it is not lost.
    goal_pause_record "$state" guidance_waiting "$end" 0 "$owner" "$question"
    printf 'auto-drive goal loop: the %s end has an answer no turn has read (guidance_waiting in loop-end.json); it ends with exit %s\n' \
      "$end" "$fallback" >&2
  else
    goal_pause_record "$state" pause_failed "$end" "$arc" "$owner" "$question"
    printf 'auto-drive goal loop: WARNING: the %s end could not pause (recipe await exit %s: %s; pause_failed in loop-end.json); it ends with exit %s\n' \
      "$end" "$arc" "$GOAL_PAUSE_ERR" "$fallback" >&2
  fi
  printf '%s\n' "$fallback"
}

goal_pause_wait_owner() {
  local td="$1" owner="$2" question="$3" target="$4" mark="$5" state="${AUTODRIVE_STATE_DIR:-}" rc
  goal_pause_run_dir >/dev/null || return 1
  [ -n "$state" ] || state="${td%/turns/*}"
  goal_pause_question_await "${owner:-$GOAL_PAUSE_OWNER}" "${question:-the question in this turn record}" "$target" "$state" "$mark" "$td"; rc=$?
  case "$rc" in
    0|86) return "$rc" ;;
    *) printf 'auto-drive goal loop: WARNING: the owner wait could not pause (recipe await exit %s: %s); it waits as before\n' "$rc" "$GOAL_PAUSE_ERR" >&2
       return 1 ;;
  esac
}

passed_up() { # passed_up <rc> <who>: 79, 75 and 86 end the run at once, unchanged
  case "$1" in
    79) end_run refused "exit 79 from ${2}: a terminal policy refusal, never retried"; finish 79 ;;
    75) end_run orphaned "exit 75 from ${2}: the recipe run above this loop exited"; finish 75 ;;
    86) end_run paused "exit 86 from ${2}: the run paused for an event; amplihack recipe resume starts it again"; finish 86 ;;
  esac
}
