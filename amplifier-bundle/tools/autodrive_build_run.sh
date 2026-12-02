#!/usr/bin/env bash
# autodrive_build_run.sh: the bookkeeping around the build loop (#3129 PR 2).
# default-workflow runs `setup`, then `loop`, then `report`.
#
#   setup            makes this invocation's fresh private state folder and
#                    writes identity.json from this run's worktree_setup. The
#                    parent is the first usable one of
#                      $AMPLIHACK_RUN_DIR/build-goal,
#                      <worktree_setup.runtime_root>/build-goal (only when it
#                        is absolute and outside the worktree),
#                      ${TMPDIR:-/tmp};
#                    a parent that is relative, holds `..`, is a symlink,
#                    belongs to another user, or is world-writable without the
#                    sticky bit is skipped. Prints one JSON line
#                    {schema_version, state_dir, branch, worktree, base,
#                     source, parent, fallback}. When worktree_setup cannot be
#                    read, source is `none` and branch and worktree are empty:
#                    the launch checkout's own branch is never used.
#                    It then links host inputs into the worktree
#                    (workflow_worktree_host_inputs.sh, #3102), which covers
#                    a run on an existing branch that step-04 does not link.
#                    Exit 0, or 1 when no parent works.
#   loop <state>     runs the shared goal loop with the build goal: the
#                    launch bundle's tools/autodrive_goal_loop.sh, called the
#                    way the autodrive-goal-loop recipe's own step calls it.
#                    Each turn is then one `amplihack recipe run` from this
#                    step's depth, as under auto-drive-to-merge; a nested run
#                    of the loop recipe would put the turn's agent past the
#                    session-depth ceiling, and a sub-recipe step would merge
#                    the loop's context, autodrive_state_dir included, back
#                    into this run and its callers. The task text and
#                    final_requirements go to the driver as files
#                    (write_context_value, #1570); the goal tool reads the
#                    rest of the context from the RECIPE_VAR_* the runner gave
#                    this step, and this tool sets none (#1561). Its scratch
#                    folder is made inside the state folder and removed on
#                    exit. The loop counts as started when a turn's
#                    reading.json is a regular file (not a link) or
#                    loop-end.json is a JSON object file.
#                      loop run exit   stdout                       exit
#                      0               loop-end.json, or the        0
#                                      fallback line with exit 0
#                      75 or 79        nothing                      the same
#                      other, before   nothing; an ERROR line on    the same
#                      it started      stderr
#                      other, after    the fallback line; a         0
#                      it started      WARNING line on stderr
#                    The fallback line is {end:null, exit, turn, error}: turn
#                    is the last turn with a reading, or null, and error is
#                    one line of at most 300 bytes. A failure after the loop
#                    started is evidence for the report, which then says
#                    INCOMPLETE, never a failed build step. Exit 2 for a
#                    usage error or a launch bundle without the loop recipe.
#   report <state>   reads the loop's loop-end.json, the outcome ledger and
#                    the run's pull request live, and prints workflow_result
#                    (schema 1). `outcomes` is [{name, status}] in ledger
#                    order, [] with no ledger, or null with one `errors` entry
#                    when the ledger cannot be read; names have control
#                    characters (U+2028 and U+2029 too) replaced and are cut
#                    to 200 characters, and no reason or evidence is copied.
#                    Outcomes never change terminal_state. Exit 0 always,
#                    except 2 for a usage error; a failed read, gh's exit 79
#                    included, is listed in `errors`.
#
# workflow_result keeps the fields 1.2.213 readers take from it
# (workflow_finalization_handoff.sh: terminal_state, terminal_success,
# handoff, pr_number). terminal_state:
#   loop end ready, the pull request open and not a draft  IMPLEMENTED_VERIFIED
#   loop end ready, the pull request open as a draft      EXISTING_OPEN_PR
#   the pull request merged                               MERGED
#   the pull request closed unmerged                      FAILED_CLOSED_UNMERGED
#   anything else (a hand-off, a stop, no pull request)   INCOMPLETE
# terminal_success is "true" for the first three. A build never hands the
# finalisation to a merge loop itself, so `handoff` is always "false".
# docs/reference/build-goal-loop.md#inputs-and-outputs.

set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" 2>/dev/null && pwd -P)" || exit 2
# shellcheck source=autodrive_build_lib.sh
. "$HERE/autodrive_build_lib.sh" || exit 2

# parent_ok <dir>: an absolute real folder of this user, without `..`, not
# world-writable unless sticky.
parent_ok() {
  local d="$1"
  case "$d" in /*) ;; *) return 1 ;; esac
  case "/$d/" in */../*) return 1 ;; esac
  [ -d "$d" ] && [ ! -L "$d" ] || return 1
  if [ -O "$d" ]; then return 0; fi
  # Another user's folder is usable only when it is world-writable and sticky
  # (the system's shared temporary folder).
  [ -n "$(find "$d" -maxdepth 0 -perm -1002 -print 2>/dev/null)" ]
}
own_parent() { # own_parent <dir>: makes <dir> (one level) private when missing
  local d="$1"
  case "$d" in /*) ;; *) return 1 ;; esac
  case "/$d/" in */../*) return 1 ;; esac
  [ -e "$d" ] || [ -L "$d" ] || { mkdir -m 700 -- "$d" 2>/dev/null || return 1; }
  [ -d "$d" ] && [ ! -L "$d" ] && [ -O "$d" ] || return 1
  [ -z "$(find "$d" -maxdepth 0 -perm -0002 ! -perm -1000 -print 2>/dev/null)" ]
}

do_setup() {
  local wt branch base rr cand kind dir src=worktree_setup fallback=false head=""
  wt="$(build_ws_field worktree_path)"; branch="$(build_ws_field branch_name)"; base="$(build_ws_field base_branch)"
  rr="$(build_ws_field runtime_root)"
  build_valid_branch "$branch" || branch=""
  case "$wt" in /*) ;; *) wt="" ;; esac
  build_valid_branch "$base" || base="${RECIPE_VAR_base_branch:-}"
  build_valid_branch "$base" || base=""
  [ -n "$branch" ] && [ -n "$wt" ] || { src=none; branch=""; wt=""; }
  if [ -n "$wt" ] && [ -d "$wt" ] && [ ! -L "$wt" ]; then
    head="$(git -C "$wt" rev-parse --verify -q 'HEAD^{commit}' 2>/dev/null || true)"
  fi
  dir=""; kind=""
  for cand in "run-dir|${AMPLIHACK_RUN_DIR:+${AMPLIHACK_RUN_DIR%/}/build-goal}" "runtime-root|${rr:+${rr%/}/build-goal}" "tmpdir|${TMPDIR:-/tmp}"; do
    kind="${cand%%|*}"; cand="${cand#*|}"
    [ -n "$cand" ] || continue
    if [ "$kind" = runtime-root ] && [ -n "$wt" ]; then
      case "${cand}/" in "${wt%/}/"*) continue ;; esac
    fi
    if [ "$kind" = tmpdir ]; then parent_ok "$cand" || continue
    else parent_ok "${cand%/*}" && own_parent "$cand" || continue; fi
    dir="$(mktemp -d "${cand%/}/build.XXXXXX" 2>/dev/null)" || continue
    chmod 700 "$dir" && [ -O "$dir" ] && break
    rmdir -- "$dir" 2>/dev/null; dir=""
  done
  [ -n "$dir" ] || { echo "ERROR: autodrive_build_run.sh setup: no usable parent for the state folder (AMPLIHACK_RUN_DIR, the runtime root, TMPDIR)" >&2; exit 1; }
  [ "$kind" = run-dir ] || fallback=true
  mkdir -m 700 -- "$dir/turns" "$dir/no-worktree" || { echo "ERROR: autodrive_build_run.sh setup: the state folder could not be filled" >&2; exit 1; }
  jq -cn --arg b "$branch" --arg w "$wt" --arg s "$src" --arg base "$base" --arg h "$head" --arg t "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
    '{schema_version:1, branch:$b, worktree:$w, source:$s, base:$base, started:$t} + (if $h == "" then {} else {head:$h} end)' | goal_atomic_write "$dir/identity.json" \
    || { echo "ERROR: autodrive_build_run.sh setup: identity.json could not be written" >&2; exit 1; }
  echo "build goal: state folder ${dir} (${kind}); branch ${branch:-unknown}, worktree ${wt:-unknown}" >&2
  # #3102: step-04 links host inputs only when it creates a branch. Linking
  # here covers a run on an existing branch too; the linker never replaces
  # anything and logs each link on stderr.
  if [ -n "$wt" ] && [ -d "$wt" ] && [ -f "$HERE/workflow_worktree_host_inputs.sh" ]; then
    bash "$HERE/workflow_worktree_host_inputs.sh" link "${RECIPE_VAR_repo_path:-.}" "$wt" >&2 \
      || echo "WARNING: build goal: host inputs could not be linked into ${wt}; the reading lists what is missing" >&2
  fi
  jq -cn --arg d "$dir" --arg b "$branch" --arg w "$wt" --arg s "$src" --arg base "$base" --arg k "$kind" --argjson f "$fallback" \
    '{schema_version:1, state_dir:$d, branch:$b, worktree:$w, base:$base, source:$s, parent:$k, fallback:$f}'
}

do_loop() {
  local sd="${1%/}" driver repo scratch rc k
  STATE="$sd"
  LOOP_SCRATCH=""
  case "$sd" in /*) ;; *) echo "usage: autodrive_build_run.sh loop <absolute state folder>" >&2; exit 2 ;; esac
  [ -d "$sd" ] && [ ! -L "$sd" ] && [ -O "$sd" ] \
    || { echo "ERROR: autodrive_build_run.sh loop: ${sd} is not a folder of this user (run setup first)" >&2; exit 2; }
  driver="$HERE/autodrive_goal_loop.sh"
  [ -f "$driver" ] && [ ! -L "$driver" ] \
    || { echo "ERROR: autodrive_build_run.sh loop: the launch bundle has no tools/autodrive_goal_loop.sh" >&2; exit 2; }
  # shellcheck source=recipe_context_value.sh
  . "$HERE/recipe_context_value.sh" || { echo "ERROR: autodrive_build_run.sh loop: recipe_context_value.sh is missing beside it" >&2; exit 2; }
  repo="${RECIPE_VAR_repo_path:-.}"
  repo="$(cd "$repo" 2>/dev/null && pwd -P)" || { echo "ERROR: autodrive_build_run.sh loop: repo_path cannot be entered" >&2; exit 2; }
  # Older direct callers may provide a state folder without continuation
  # identity. Preserve their existing loop entry point. Continuations created
  # by build setup carry identity.json and use recovery when its path is gone.
  if [ -e "$sd/identity.json" ] && [ ! -L "$sd/identity.json" ]; then
    build_identity_load || { echo "ERROR: autodrive_build_run.sh loop: the continuation identity could not be read" >&2; exit 2; }
    build_run_branch || { echo "ERROR: autodrive_build_run.sh loop: the run branch is not known from the continuation identity" >&2; exit 2; }
    if [ -n "$ID_WORKTREE" ] && [ ! -d "$ID_WORKTREE" ]; then
      build_worktree_recover "$repo" "$BUILD_BRANCH" "$ID_HEAD"
      recover_rc=$?
      case "$recover_rc" in
        0)
          jq -c --arg w "$BUILD_WT_PATH" '.worktree = $w | .source = "recovered"' "$sd/identity.json" | goal_atomic_write "$sd/identity.json" \
            || { echo "ERROR: autodrive_build_run.sh loop: recovered worktree identity could not be written" >&2; exit 2; }
          ;;
        2) ;;
        *) echo "ERROR: autodrive_build_run.sh loop: cannot recover the missing worktree: ${BUILD_WT_WHY}" >&2; exit 2 ;;
      esac
    fi
  fi
  # The scratch folder lives in the private state folder, so the run makes no
  # file outside it.
  scratch="$(mktemp -d "$sd/.build-loop.XXXXXX")" || { echo "ERROR: autodrive_build_run.sh loop: no scratch folder in ${sd}" >&2; exit 1; }
  # The trap runs after this function returns, so it names a global.
  LOOP_SCRATCH="$scratch"
  trap '[ -z "$LOOP_SCRATCH" ] || rm -rf -- "$LOOP_SCRATCH"' EXIT
  # write_context_value makes its temporary file in TMPDIR, here the scratch
  # folder, so the task text never leaves the state folder (S-D3).
  for k in task_description final_requirements; do
    TMPDIR="$scratch" write_context_value "$k" "$scratch/$k" 2>/dev/null || : > "$scratch/$k"
  done
  # The goal tool reads the rest of this run's context from the RECIPE_VAR_*
  # the runner gave this step; nothing here sets one (#1561). The driver runs
  # it from the launch checkout with AUTODRIVE_REPO set.
  set -- --goal-tool autodrive_build_goal.sh --goal-file skills/default-workflow/goal-build-pr.md \
    --state-dir "$sd" --repo "$repo" --task-file "$scratch/task_description" --notes-file "$scratch/final_requirements"
  [ -z "${RECIPE_VAR_step_recovery_dir:-}" ] || set -- "$@" --recovery-dir "$RECIPE_VAR_step_recovery_dir"
  echo "build goal: the shared goal loop runs with its state in ${sd}" >&2
  # The shared driver itself, as the autodrive-goal-loop recipe's step runs
  # it. Each turn is a fresh `amplihack recipe run autodrive-goal-turn` from
  # this step's depth; a nested `recipe run` of the loop recipe would put the
  # turn's agent past the session-depth ceiling.
  (cd "$repo" && exec bash "$driver" "$@") >&2
  rc=$?
  if [ "$rc" -eq 0 ]; then
    if goal_json_file "$sd/loop-end.json" 65536; then jq -c . "$sd/loop-end.json"
    else fallback_line 0 "$(last_turn "$sd")" "the goal loop run exited 0 and left no loop-end.json in ${sd}"; fi
    return 0
  fi
  case "$rc" in 75|79) exit "$rc" ;; esac
  if ! loop_started "$sd"; then
    echo "ERROR: autodrive_build_run.sh loop: the goal loop run exited ${rc} before its first turn; nothing in ${sd} shows the loop started" >&2
    exit "$rc"
  fi
  # The loop ran at least one turn, so the work may be pushed and its pull
  # request open. A later failure is evidence for the report and the next
  # run, never a failed build.
  echo "WARNING: autodrive_build_run.sh loop: the goal loop run exited ${rc} after it started; its turn records are in ${sd}/turns" >&2
  fallback_line "$rc" "$(last_turn "$sd")" "the goal loop run exited ${rc} after it started; its turn records are in ${sd}/turns"
}

# loop_started <state>: a turn's reading.json is a regular file (not a link),
# or loop-end.json is a JSON object file.
loop_started() {
  local n
  goal_json_file "$1/loop-end.json" 65536 && return 0
  for n in $(goal_turn_numbers "$1/turns"); do
    [ -f "$1/turns/$n/reading.json" ] && [ ! -L "$1/turns/$n/reading.json" ] && return 0
  done
  return 1
}

# last_turn <state>: the highest turn number with a regular reading.json, or
# "null".
last_turn() {
  local n last=null
  for n in $(goal_turn_numbers "$1/turns"); do
    [ -f "$1/turns/$n/reading.json" ] && [ ! -L "$1/turns/$n/reading.json" ] && last="$((10#$n))"
  done
  printf '%s' "$last"
}

# fallback_line <exit> <turn|null> <error>: the one JSON line printed in place
# of loop-end.json.
fallback_line() {
  jq -cn --argjson x "$1" --argjson t "$2" --arg e "$(printf '%s' "$3" | goal_clean_line 300)" \
    '{end:null, exit:$x, turn:$t, error:$e}'
}

# last_turn_json <state>: the newest turn's result.json as {number, outcome,
# class, detail, retryable}, or null when no turn left one. class, detail and
# retryable are the runner's own failure marker that the loop copied into a
# failed turn's result; they are null for a turn that did not fail.
last_turn_json() {
  local n last=""
  for n in $(goal_turn_numbers "$1/turns"); do
    goal_json_file "$1/turns/$n/result.json" 65536 && last="$n"
  done
  [ -n "$last" ] || { printf 'null'; return 0; }
  jq -c --argjson n "$((10#$last))" '
    def s: if type == "string" and . != "" then . else null end;
    {number:$n, outcome:(.outcome | s), class:(.failure.class? | s), detail:(.failure.detail? | s),
     retryable:(.failure.retryable? | if . == true or . == "true" then true elif . == false or . == "false" then false else null end)}' \
    "$1/turns/$last/result.json" 2>/dev/null || printf 'null'
}

# undelivered_json <worktree> <branch> <base>: sets UNDEL to what a build
# that delivered nothing left in its worktree, read with read-only git only. Commits not on
# the branch's upstream (or, without one, on origin/<branch>, then
# origin/<base>), and staged, unstaged and untracked paths. A git read that
# fails is added to the report's errors and its list stays empty. It runs
# in the report's own shell, not a subshell, so those errors are kept.
undelivered_json() {
  local wt="$1" br="$2" base="$3" range="" commits='[]' st='[]' un='[]' ut='[]' raw v
  if [ -n "$wt" ] && [ -d "$wt" ] && git -C "$wt" rev-parse --is-inside-work-tree >/dev/null 2>&1; then
    if git -C "$wt" rev-parse --verify -q '@{upstream}' >/dev/null 2>&1; then range='@{upstream}..HEAD'
    elif [ -n "$br" ] && git -C "$wt" rev-parse --verify -q "refs/remotes/origin/$br" >/dev/null 2>&1; then range="refs/remotes/origin/$br..HEAD"
    elif [ -n "$base" ] && git -C "$wt" rev-parse --verify -q "refs/remotes/origin/$base" >/dev/null 2>&1; then range="refs/remotes/origin/$base..HEAD"
    else addr "the unpushed commits in ${wt} could not be listed: no upstream, origin/${br:-?} or origin/${base:-?}"; fi
    if [ -n "$range" ]; then
      if raw="$(git -C "$wt" log --format='%H%x09%s' "$range" -- 2>/dev/null)"; then
        commits="$(printf '%s' "$raw" | jq -Rsc 'split("\n") | map(select(length > 0) | split("\t") | {sha:.[0], subject:(.[1:] | join("\t"))})')"
      else addr "git log ${range} failed in ${wt}"; fi
    fi
    # Entries are "XY path", NUL-ended (here 0x1E-ended); a rename or copy
    # adds its source as the next field, which is skipped.
    if raw="$(git -C "$wt" status --porcelain=v1 -z --untracked-files=all 2>/dev/null | tr '\000' '\036')" \
       && v="$(printf '%s' "$raw" | jq -Rsc '
        split("\u001e") as $f
        | reduce range(0; $f | length) as $i ({skip:false, s:[], u:[], t:[]};
            if .skip then .skip = false
            elif ($f[$i] | length) < 4 then .
            else ($f[$i][0:1]) as $x | ($f[$i][1:2]) as $y | ($f[$i][3:]) as $p
              | if $x == "?" then .t += [$p]
                else (if $x != " " then .s += [$p] else . end)
                   | (if $y != " " then .u += [$p] else . end)
                   | (if $x == "R" or $x == "C" then .skip = true else . end)
                end
            end)
        | {staged:.s, unstaged:.u, untracked:.t}')" && [ -n "$v" ]; then
      st="$(jq -c .staged <<<"$v")"; un="$(jq -c .unstaged <<<"$v")"; ut="$(jq -c .untracked <<<"$v")"
    else addr "git status failed in ${wt}"; fi
  else
    addr "the worktree ${wt:-(unknown)} cannot be read, so the undelivered work is not listed"
  fi
  UNDEL="$(jq -cn --arg b "$br" --arg w "$wt" --arg base "$base" --argjson c "$commits" --argjson s "$st" --argjson u "$un" --argjson t "$ut" \
    '{branch:(if $b == "" then null else $b end), worktree:(if $w == "" then null else $w end), base:(if $base == "" then null else $base end),
      unpushed_commits:$c, staged:$s, unstaged:$u, untracked:$t}')"
}

# no_commit_since_start <worktree> <start head> <base>: succeeds only when the
# build made no commit. An allowed no-op must change nothing, and a commit the
# build pushed with no pull request is undelivered work, not a no-op, though
# nothing is left unpushed (#3427). HEAD is compared with the head recorded
# when the loop's state was set up (identity.json `head`), so a commit the
# branch held before the run does not count against it. Without a recorded
# head, HEAD must hold no commit beyond origin/<base>. When neither can be
# read the no-op is not confirmed and the reason is kept in `errors`.
no_commit_since_start() {
  local wt="$1" start="$2" base="$3" h n
  if [ -n "$start" ]; then
    h="$(git -C "$wt" rev-parse --verify -q 'HEAD^{commit}' 2>/dev/null)" \
      || { addr "the no-op cannot be confirmed: HEAD cannot be read in ${wt}"; return 1; }
    [ "$h" = "$start" ]; return
  fi
  if [ -z "$base" ] || ! git -C "$wt" rev-parse --verify -q "refs/remotes/origin/$base" >/dev/null 2>&1; then
    addr "the no-op cannot be confirmed: no start head was recorded and origin/${base:-?} cannot be read in ${wt}"; return 1
  fi
  n="$(git -C "$wt" rev-list --count "refs/remotes/origin/$base..HEAD" -- 2>/dev/null)" \
    || { addr "git rev-list origin/${base}..HEAD failed in ${wt}"; return 1; }
  [ "$n" = 0 ]
}

do_report() {
  local STATE="${1%/}" end="none" detail="" turn=null errs='[]' n="" how="" v rc url="" pstate="" draft=null ts success outcomes delivered=null allow=false last undel=null counts
  case "$STATE" in /*) ;; *) echo "usage: autodrive_build_run.sh report <absolute state folder>" >&2; exit 2 ;; esac
  addr() { errs="$(jq -cn --argjson e "$errs" --arg m "$(printf '%s' "$1" | goal_clean_line 300)" '$e + [$m]')"; }
  if goal_json_file "$STATE/loop-end.json" 65536; then
    end="$(jq -r '.end // "none" | tostring' "$STATE/loop-end.json")"
    detail="$(jq -r '.detail // "" | tostring' "$STATE/loop-end.json" | goal_clean_line 600)"
    turn="$(jq -c '.turn // null' "$STATE/loop-end.json")"
  else
    addr "the loop left no loop-end.json in ${STATE}"
  fi
  LAUNCH="${RECIPE_VAR_repo_path:-.}"; LAUNCH="$(cd "$LAUNCH" 2>/dev/null && pwd -P)" || LAUNCH="$PWD"
  if build_repo_slug "$LAUNCH"; then
    build_run_branch || :
    n="$(jq -r '.number // empty | tostring' "$STATE/pr.json" 2>/dev/null)"; how=state
    if ! goal_is_pr "$n" && [ -n "$BUILD_BRANCH" ]; then
      v="$(gh pr list --head "$BUILD_BRANCH" --state all --limit 30 --json number,headRefName,isCrossRepository 2>/dev/null)"; rc=$?
      if [ "$rc" -eq 0 ]; then
        n="$(printf '%s' "$v" | jq -r --arg b "$BUILD_BRANCH" '[.[]? | select(.headRefName == $b and .isCrossRepository == false) | .number] | max // empty' 2>/dev/null)"; how=branch
      else addr "gh pr list --head exited ${rc}"; fi
    fi
    goal_is_pr "$n" || { n="${RECIPE_VAR_pr_number:-}"; how=context; }
    if goal_is_pr "$n"; then
      v="$(gh pr view "$n" --json number,url,state,isDraft,isCrossRepository 2>/dev/null)"; rc=$?
      if [ "$rc" -eq 0 ] && printf '%s' "$v" | jq -e 'type == "object" and .isCrossRepository == false' >/dev/null 2>&1; then
        url="$(printf '%s' "$v" | jq -r '.url // empty | strings')"; pstate="$(printf '%s' "$v" | jq -r '.state // empty | strings')"
        draft="$(printf '%s' "$v" | jq -c 'if (.isDraft | type) == "boolean" then .isDraft else null end')"
      else addr "pull request #${n} could not be read (gh pr view exit ${rc})"; fi
    else n=""; how=none; fi
  else
    addr "the repository is unknown: ${BUILD_REPO_ERR}"
  fi
  # The required outcomes, by name and status only, in ledger order. No ledger
  # is an empty list; a ledger that cannot be read is null and one error.
  # reason and evidence stay in the ledger and the turn records.
  outcomes='[]'
  if [ -e "$STATE/outcomes.json" ] || [ -L "$STATE/outcomes.json" ]; then
    if goal_json_file "$STATE/outcomes.json" 524288 && v="$(jq -c '
        .outcomes
        | if type != "array" then error("no outcomes array") else . end
        | map(if type == "object" and (.name | type) == "string" and (.name | length) > 0
                 and (.status == "met" or .status == "unmet" or .status == "rejected")
              then {name:(.name | gsub("[\\p{Cc}\u2028\u2029]"; " ") | .[0:200]), status}
              else error("a malformed outcome") end)' "$STATE/outcomes.json" 2>/dev/null)"; then
      outcomes="$v"
    else
      outcomes=null
      addr "the outcome ledger ${STATE}/outcomes.json could not be read (a link, over 512 KiB, not JSON, no outcomes array, or an outcome without a name or with a status other than met, unmet or rejected)"
    fi
  fi
  case "$pstate:$draft:$end" in
    MERGED:*) ts=MERGED; success=true ;;
    CLOSED:*) ts=FAILED_CLOSED_UNMERGED; success=false ;;
    OPEN:false:ready|OPEN:false:merged) ts=IMPLEMENTED_VERIFIED; success=true ;;
    OPEN:true:ready) ts=EXISTING_OPEN_PR; success=true ;;
    *) ts=INCOMPLETE; success=false ;;
  esac
  # #3427: whether the build delivered. An open, draft or merged pull request
  # is a delivery. A closed one is a delivery only when this run recorded it
  # itself (pr.json, found_by "state") or the loop itself ended `closed`; a
  # closed pull request found only by branch or context may predate this run,
  # so it is read as no pull request. A pull request whose state could not be
  # read counts when this run recorded it and is unknown otherwise. With no
  # pull request that counts, a run whose settings allow a no-op and whose
  # worktree holds no change, no unpushed commit and no commit made since
  # the loop started (a pushed commit with no pull request is not a no-op) is
  # a delivery too; any
  # other run is not, and `undelivered` lists what it left. A failed lookup
  # (`gh pr list --head` failed, or the repository is unknown) shows no pull
  # request: with no pr.json the loop's own record holds none, so the run is
  # not delivered and `errors` holds the failed lookup. delivered is null only
  # when a pull request was found by branch or context and its state could
  # not be read: one exists, but the report cannot tell whether it counts.
  # Read-only: nothing here changes the worktree.
  case "${RECIPE_VAR_allow_no_op:-}" in true|True|TRUE|1|yes) allow=true ;; esac
  last="$(last_turn_json "$STATE")"
  counts=none
  if goal_is_pr "$n"; then
    case "$pstate" in
      CLOSED) if [ "$how" = state ] || [ "$end" = closed ]; then counts=yes; fi ;;
      "") if [ "$how" = state ]; then counts=yes; else counts=unknown; fi ;;
      *) counts=yes ;;
    esac
  fi
  if [ "$counts" = yes ]; then
    delivered=true
  else
    build_identity_load >/dev/null 2>&1 || :
    undelivered_json "$ID_WORKTREE" "${ID_BRANCH:-$BUILD_BRANCH}" "$ID_BASE"; undel="$UNDEL"
    if [ "$counts" = unknown ]; then
      delivered=null
    elif [ "$allow" = true ] && jq -e '[.unpushed_commits, .staged, .unstaged, .untracked] | all(length == 0)' <<<"$undel" >/dev/null 2>&1 \
       && [ -n "$ID_WORKTREE" ] && [ -d "$ID_WORKTREE" ] && no_commit_since_start "$ID_WORKTREE" "$ID_HEAD" "$ID_BASE"; then
      delivered=true; undel=null
    else
      delivered=false
    fi
  fi
  jq -cn --arg end "$end" --arg d "$detail" --argjson turn "$turn" --arg n "$n" --arg how "$how" --arg u "$url" --arg ps "$pstate" \
    --argjson draft "$draft" --arg ts "$ts" --arg ok "$success" --argjson errs "$errs" --arg st "$STATE" --argjson outcomes "$outcomes" \
    --argjson delivered "$delivered" --argjson allow "$allow" --argjson last "$last" --argjson undel "$undel" '
    {schema_version:1, end:$end, detail:$d, turn:$turn, pr_number:$n, pr_url:$u, pr_found_by:$how,
     pr_state:(if $ps == "" then null else $ps end), pr_draft:$draft, terminal_state:$ts, terminal_success:$ok,
     terminal_reason:("the build loop ended " + $end + (if $d == "" then "" else ": " + $d end)), handoff:"false",
     state_dir:$st, outcomes:$outcomes, errors:$errs, delivered:$delivered, allow_no_op:$allow, last_turn:$last}
    + (if $undel == null then {} else {undelivered:$undel} end)'
  return 0
}

case "${1:-}" in
  setup) [ "$#" -eq 1 ] || { echo "usage: autodrive_build_run.sh setup" >&2; exit 2; }; do_setup ;;
  loop) [ "$#" -eq 2 ] || { echo "usage: autodrive_build_run.sh loop <state_dir>" >&2; exit 2; }; do_loop "$2" ;;
  report) [ "$#" -eq 2 ] || { echo "usage: autodrive_build_run.sh report <state_dir>" >&2; exit 2; }; do_report "$2" ;;
  *) echo "usage: autodrive_build_run.sh setup|loop <state_dir>|report <state_dir>" >&2; exit 2 ;;
esac
