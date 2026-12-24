# shellcheck shell=bash
# autodrive_goal_lib.sh: the shared helpers of the goal loop (#3129).
#
# Sourced by autodrive_goal_loop.sh, autodrive_goal_turn.sh and goal tools;
# never executed. It defines functions only: no top-level commands and no
# shell-option changes. Bash 3.2 safe (macOS /bin/bash).
#
# Validators (return 0 or 1, print nothing):
#   goal_is_pr <s>         ^[1-9][0-9]{0,9}$
#   goal_is_word <s>       an action or final word, ^[a-z][a-z0-9-]{0,31}$
#   goal_is_entry <s>      empty, or a guidance entry name
#   goal_is_sha <s>        40 or 64 lowercase hex characters
# Checks that print one ERROR line and return 1:
#   goal_check_turn_dir <dir>    a real 0700 folder of this user, named
#                                <state>/turns/<digits>; with AUTODRIVE_STATE_DIR
#                                set, under exactly that folder
#   goal_bundle_file <root> <rel> a regular file under <root>, never a symlink,
#                                no absolute path, no `..`, no leading `-`;
#                                prints the path
# Writers and text:
#   goal_atomic_write <path>     stdin to <path> (umask 077, temp file, mv)
#   goal_clean_text              stdin to stdout without control characters
#                                (newline and tab kept)
#   goal_clean_line <bytes>      one line: control characters become spaces,
#                                cut at <bytes>
#   goal_secret_screen <file>    0 when clean; 1 with GOAL_SECRET_CLASS set
#   goal_neutralise              stdin to stdout with @mentions in backticks
#                                and remote images replaced
#   goal_json_file <file> <max>  0 when <file> is a regular file of at most
#                                <max> bytes holding one JSON object
#   goal_turn_numbers <turns>    the turn folder names in <turns>, ascending
#   goal_last_line <log>         the last line that is neither blank nor a
#                                failure_class marker, cleaned
#   goal_run_log_line <text>     one line appended to $AMPLIHACK_RECIPE_LOG
# Reading waits:
#   goal_read_guidance           a reading's wait for guidance after a declined
#                                GitHub read, listed by `recipe waiting`
#   goal_read_waiting_clear      removes the waiting record that wait wrote
# The driver's waits after a repeated pre-agent failure (#3599), at the end:
#   goal_harness, goal_harness_account, goal_class_recovery <class>,
#   goal_class_wait <class>
#
# docs/reference/autodrive-goal-loop.md is the specification.

goal_is_pr() { [[ "${1:-}" =~ ^[1-9][0-9]{0,9}$ ]]; }
goal_is_word() { [[ "${1:-}" =~ ^[a-z][a-z0-9-]{0,31}$ ]]; }
goal_is_entry() {
  [ -z "${1:-}" ] || [[ "$1" =~ ^[0-9]{8}T[0-9]{6}\.[0-9]{9}Z-[0-9]+-[0-9]+\.md$ ]]
}
goal_is_sha() { [[ "${1:-}" =~ ^([0-9a-f]{40}|[0-9a-f]{64})$ ]]; }

# The CI endpoints and guidance target must belong to the numbered PR.
goal_github_pr_repo() {
  [[ "$1" =~ ^https://github\.com/([A-Za-z0-9_-]+)/([A-Za-z0-9._-]+)/pull/([0-9]+)$ ]] &&
    [ "${BASH_REMATCH[3]}" = "$2" ] || return 1
  case "${BASH_REMATCH[2]}" in .|..) return 1 ;; esac
  printf '%s/%s\n' "${BASH_REMATCH[1]}" "${BASH_REMATCH[2]}"
}

# The driver delivers the entry from its own mark when the reading returns.
# While it waits, the run's folder (AMPLIHACK_RUN_DIR) has waiting.json with
# class github-rate-limit and the declined resource, as do_wait_owner writes
# it, and the run log gets one line, so `amplihack recipe waiting` lists the
# run. The record is removed when the wait returns; a reading that exits on a
# signal removes it in its EXIT trap with goal_read_waiting_clear. Writing
# the record or the line is best effort and changes nothing else; a record
# that is not written is reported on standard error.
goal_read_guidance() {
  local rc=0 entry response="$GH_READ_DIR/rate-limit-guidance.json"
  local resource="${GH_READ_DECLINED_RESOURCE:-}" waiting=""
  local record="$GH_READ_DIR/reading-waiting.json"
  GOAL_READ_WAITING=""
  case "${AMPLIHACK_RUN_DIR:-}" in
    /*) [ -d "$AMPLIHACK_RUN_DIR" ] && [ ! -L "$AMPLIHACK_RUN_DIR" ] && waiting="${AMPLIHACK_RUN_DIR%/}/waiting.json" ;;
  esac
  if [ -n "$waiting" ]; then
    jq -cn --arg r "${AMPLIHACK_RUN_ID:-}" --arg t "${GUIDANCE_TARGET:-}" \
      --arg q "GitHub declined a ${resource:-GitHub} read and gave no retry deadline. The reading waits for guidance." \
      --arg n "${TD:+${TD##*/}}" --arg s "$(date -u +%Y-%m-%dT%H:%M:%SZ)" --arg c github-rate-limit --arg res "$resource" \
      '{kind:"waiting", run_id:$r, target:$t, owner:"", question:$q, turn:$n, started_at:$s, class:$c, resource:$res}' \
      | goal_atomic_write "$record" 2>/dev/null &&
      goal_atomic_write "$waiting" < "$record" 2>/dev/null && GOAL_READ_WAITING="$waiting"
  fi
  [ -n "${GOAL_READ_WAITING:-}" ] ||
    echo "goal loop reading: no waiting record was written for this guidance wait (run folder '${AMPLIHACK_RUN_DIR:-}'); recipe waiting does not list it" >&2
  goal_run_log_line "goal loop reading: GitHub declined a ${resource:-GitHub} read with no retry deadline; the run waits for guidance"
  gh_goal_command "${AMPLIHACK_BIN:-amplihack}" recipe guidance wait "--since=$GUIDANCE_SINCE" \
    ${GUIDANCE_TARGET:+"$GUIDANCE_TARGET"} >"$response" || rc=$?
  goal_read_waiting_clear
  [ "$rc" -eq 0 ] || return "$rc"
  entry="$(goal_guidance_wait_event < "$response" | jq -r 'select(.event == "guidance") | .entry | strings')" || return 1
  [ -n "$entry" ] && goal_is_entry "$entry"
}

# Removes the waiting record goal_read_guidance wrote, and no other file.
goal_read_waiting_clear() {
  if [ -n "${GOAL_READ_WAITING:-}" ] &&
    cmp -s -- "$GOAL_READ_WAITING" "$GH_READ_DIR/reading-waiting.json"; then
    rm -f -- "$GOAL_READ_WAITING"
  fi
  GOAL_READ_WAITING=""
}

# The CLI can print startup diagnostics before its final JSON event.
goal_guidance_wait_event() {
  tail -n 1 | jq -ce 'objects | select(.event | type == "string")'
}

goal_ci_cache_dir() {
  local cache="$1/ci-rest"
  if [ ! -L "$cache" ] && mkdir -p -- "$cache" && goal_private_dir_ok "$cache"; then
    printf '%s\n' "$cache"
  else
    echo 'the conditional CI cache directory is unavailable' >&2
    return 1
  fi
}

# Read a numbered PR in one request once the repository is known. A caller
# outside the loop has no private state and reads without a cache. Source
# workflow_gh_retry.sh and workflow_github_repo.sh before calling this helper.
goal_rest_pr_view() (
  local pr="$1" state="${2:-}" scratch="${TMPDIR:-/tmp}" cache=""
  # The conditional reader consumes these dynamically scoped settings.
  # shellcheck disable=SC2034
  local GH_READ_DIR GH_READ_ONCE=true GH_GOAL_PID="" GH_REST_HOST="" GH_REST_REPO=""
  umask 077
  [[ "$pr" =~ ^[0-9]+$ ]] || return 1
  if goal_private_dir_ok "$state"; then
    scratch="$state"
    cache="$(goal_ci_cache_dir "$state")" || cache=""
  fi
  GH_READ_DIR="$(mktemp -d "$scratch/pr-rest.XXXXXX")" || return 1
  trap 'gh_goal_cancel; rm -rf -- "$GH_READ_DIR"' EXIT
  trap 'exit 129' HUP; trap 'exit 130' INT; trap 'exit 143' TERM
  gh_rest_repo_context "${3:-}" || return $?
  gh_rest_get "repos/$GH_REST_REPO/pulls/$pr" "$cache" \
    "type == \"object\" and .number == (\"$pr\" | tonumber)" || return $?
  jq -c '
    def repo_name: (.full_name // "") | ascii_downcase;
    {state:(if .merged == true then "MERGED" else (.state // "" | ascii_upcase) end),
     headRefOid:(.head.sha | strings // null), headRefName:(.head.ref | strings // null),
     isCrossRepository:((.head.repo | repo_name) as $head_repo
       | $head_repo == "" or $head_repo != (.base.repo | repo_name))}
  ' "$GH_READ_BODY"
)

# goal_private_dir_ok <dir>: a real folder of this user with mode exactly 0700.
goal_private_dir_ok() {
  [ -d "$1" ] && [ ! -L "$1" ] && [ -O "$1" ] \
    && [ -n "$(find "$1" -maxdepth 0 -perm 700 -print 2>/dev/null)" ]
}

goal_check_turn_dir() {
  local dir="${1:-}" label parent
  case "$dir" in
    /*) ;;
    *) echo "ERROR: turn folder '${dir}' is not an absolute path" >&2; return 1 ;;
  esac
  label="${dir##*/}"; parent="${dir%/*}"
  if ! [[ "$label" =~ ^[0-9]{1,9}$ ]] || [ "${parent##*/}" != turns ]; then
    echo "ERROR: ${dir} is not a turn folder (<state>/turns/<number>)" >&2; return 1
  fi
  if [ -n "${AUTODRIVE_STATE_DIR:-}" ] && [ "$parent" != "${AUTODRIVE_STATE_DIR%/}/turns" ]; then
    echo "ERROR: ${dir} is not under this run's turns folder ${AUTODRIVE_STATE_DIR%/}/turns" >&2; return 1
  fi
  if ! goal_private_dir_ok "$parent" || ! goal_private_dir_ok "$dir"; then
    echo "ERROR: ${dir} or its turns folder is a symlink, not owned by this user, or not mode 0700" >&2; return 1
  fi
  return 0
}

goal_bundle_file() {
  local root="${1:-}" rel="${2:-}"
  case "$rel" in
    ''|/*|-*|*/../*|../*|*/..|..) echo "ERROR: '${rel}' is not a relative path inside the launch bundle" >&2; return 1 ;;
  esac
  case "$root" in /*) ;; *) echo "ERROR: the launch bundle root is not absolute" >&2; return 1 ;; esac
  if [ -L "$root/$rel" ] || [ ! -f "$root/$rel" ]; then
    echo "ERROR: ${root}/${rel} is not a regular file in the launch bundle" >&2; return 1
  fi
  printf '%s\n' "$root/$rel"
}

goal_atomic_write() {
  local path="${1:-}" tmp
  [ -n "$path" ] || return 1
  tmp="$(umask 077 && mktemp "${path%/*}/.${path##*/}.XXXXXX")" || return 1
  if ! cat > "$tmp"; then rm -f -- "$tmp"; return 1; fi
  mv -f -- "$tmp" "$path" || { rm -f -- "$tmp"; return 1; }
}

goal_write_ci_result() {
  jq -c --arg head "$2" --arg base "$3" --arg base_sha "$4" '
    . as $ci | {outcome:"checks-complete", checks_state:.state, head:$head, base:$base, base_sha:$base_sha, summary:(
      if .state == "passed" then "the checks at the head completed and passed"
      elif .state == "failed" then "the checks at the head completed and at least one failed"
      else "the checks at the head completed with unverified results" end)}
    + (if (.unverified_checks | length) > 0 then {unverified_checks} else {} end)
    | if $ci.execution_detail then
        . + ($ci | {execution_detail}) | .summary += ". " + .execution_detail
      else . end
    | if $ci.required_error then
        . + ($ci | {counts, required_error})
        | .summary += ". The required-check policy is incomplete: " + .required_error
      else . end' "$1" \
    | goal_atomic_write "$5"
}

goal_clean_text() { LC_ALL=C tr -d '\000-\010\013-\037\177'; }

goal_clean_line() {
  LC_ALL=C tr '\000-\037\177' ' ' | head -c "${1:-500}" | LC_ALL=C sed -e 's/[[:space:]]*$//'
}

# goal_json_file <file> <max_bytes>
goal_json_file() {
  local f="${1:-}" max="${2:-65536}" size
  [ -f "$f" ] && [ ! -L "$f" ] || return 1
  size="$(wc -c < "$f" | tr -d '[:space:]')" || return 1
  [ "${size:-0}" -le "$max" ] || return 1
  jq -e 'type == "object"' "$f" >/dev/null 2>&1
}

goal_turn_numbers() {
  find "${1:-}" -mindepth 1 -maxdepth 1 -type d -name '[0-9]*' 2>/dev/null | sed 's#.*/##' \
    | grep -E '^[0-9]{1,9}$' | sort -n
}

# goal_last_line <log>: the log's last line that is neither blank nor a
# runner failure_class marker, as one clean line. Nothing is matched against
# its wording: the loop only compares one turn's line with the next (#3286).
goal_last_line() {
  [ -f "${1:-}" ] || return 0
  LC_ALL=C awk '!/^amplihack\.recipe\.failure_class / && /[^[:space:]]/ { last = $0 } END { print last }' "$1" 2>/dev/null \
    | goal_clean_line 300
}

# goal_run_log_line <text>: one line appended to the run's own log, named by
# AMPLIHACK_RECIPE_LOG, when that is an absolute path to a regular file of
# this user that is not a symlink. Best effort and silent: a log that cannot
# be written never changes what the loop does (#3286).
goal_run_log_line() {
  local log="${AMPLIHACK_RECIPE_LOG:-}"
  case "$log" in /*) ;; *) return 0 ;; esac
  [ -f "$log" ] && [ ! -L "$log" ] && [ -O "$log" ] || return 0
  printf '%s\n' "$(printf '%s' "${1:-}" | goal_clean_line 2000)" >> "$log" 2>/dev/null || :
}

# goal_secret_screen <file>: token prefixes, AWS keys, PEM keys, Authorization
# and Bearer values, and the values of this process's environment variables
# whose names hold TOKEN, SECRET or KEY. The values reach grep through a pipe
# (process substitution), never argv or a file.
goal_secret_screen() {
  local f="${1:-}" name
  GOAL_SECRET_CLASS=""
  [ -f "$f" ] || return 0
  if LC_ALL=C grep -Eq 'gh[pousr]_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,}' "$f"; then GOAL_SECRET_CLASS="GitHub token"
  elif LC_ALL=C grep -Eq 'AKIA[0-9A-Z]{16}' "$f"; then GOAL_SECRET_CLASS="AWS access key"
  elif LC_ALL=C grep -Eq -- '-----BEGIN [A-Z ]*PRIVATE KEY-----' "$f"; then GOAL_SECRET_CLASS="private key"
  elif LC_ALL=C grep -Eqi 'authorization[[:space:]]*:[[:space:]]*(bearer|basic|token)[[:space:]]+[^[:space:]]{8,}' "$f"; then GOAL_SECRET_CLASS="Authorization header"
  elif LC_ALL=C grep -Eqi 'bearer[[:space:]]+[A-Za-z0-9._~+/=-]{16,}' "$f"; then GOAL_SECRET_CLASS="Bearer token"
  elif LC_ALL=C grep -Eq 'sk-[A-Za-z0-9_-]{20,}|xox[baprs]-[A-Za-z0-9-]{10,}' "$f"; then GOAL_SECRET_CLASS="API key"
  elif LC_ALL=C grep -Fq -f <(
      for name in $(compgen -e); do
        case "$name" in
          RECIPE_VAR_*|*_PATH|*_FILE|*_DIR|*_DIRS) ;;
          *TOKEN*|*SECRET*|*KEY*) printf '%s\n' "${!name}" | awk 'length($0) >= 8' ;;
        esac
      done
      printf '%s\n' 'amplihack-goal-loop-no-secret-placeholder-3129') "$f"; then
    GOAL_SECRET_CLASS="environment secret"
  fi
  [ -z "$GOAL_SECRET_CLASS" ]
}

# goal_neutralise: @mentions go in backticks so nobody is notified, and
# markdown or HTML images are replaced, so published text loads nothing.
goal_neutralise() {
  LC_ALL=C sed -E \
    -e 's/!\[[^]]*\]\([^)]*\)/[image removed]/g' \
    -e 's/<[Ii][Mm][Gg][^>]*>/[image removed]/g' \
    -e 's/(^|[^`A-Za-z0-9_])@([A-Za-z0-9][A-Za-z0-9-]*(\/[A-Za-z0-9._-]+)?)/\1`@\2`/g'
}

# goal_turn_no_merge <merge_allowed> and goal_turn_dry_run <authorisation
# json>: the `-c` inputs that give a nested turn run the drive's own merge
# authority (#3587). The turn run captures its own invocation, and the runner
# adds that record to every agent prompt in the run; without these inputs it
# says merging is off, whatever the drive allows. Merging stays off unless the
# drive's captured invocation allows it and the drive's context leaves
# no_merge and autodrive_dry_run exactly false, as the merge action narrows
# it. This grants nothing: the merge action reads only the drive's own
# invocation file.
goal_turn_no_merge() {
  if [ "${1:-}" = true ] && [ "${RECIPE_VAR_no_merge:-}" = false ] && [ "${RECIPE_VAR_autodrive_dry_run:-false}" = false ]; then
    echo no_merge=false
  else
    echo no_merge=true
  fi
}
goal_turn_dry_run() {
  if [ "$(printf '%s' "${1:-}" | jq -r '.dry_run' 2>/dev/null)" = true ] || [ "${RECIPE_VAR_autodrive_dry_run:-false}" = true ]; then
    echo autodrive_dry_run=true
  else
    echo autodrive_dry_run=false
  fi
}

# Waits after a repeated pre-agent failure (#3599). The driver's own: they
# read its TD, TURN, NEWEST, GUIDE_TARGET and LIMIT_RESET and call its say,
# passed_up, end_run and finish.
goal_harness() { # the harness the turns run on, from the closed set the launcher writes
  case "${AMPLIHACK_AGENT_BINARY:-}" in claude|codex|copilot|gemini|agy) printf '%s' "$AMPLIHACK_AGENT_BINARY" ;; esac
}
goal_harness_account() { # the label of the harness's own home folder, or "default"; never a login
  local v=""
  case "$(goal_harness)" in codex) v="${CODEX_HOME:-}" ;; claude) v="${CLAUDE_CONFIG_DIR:-}" ;; copilot) v="${COPILOT_HOME:-}" ;;
    gemini) v="${GEMINI_CLI_HOME:-}" # one launch's private home stands for the user's own
      case "$v" in */gemini-home-*) v="${AMPLIHACK_GEMINI_USER_HOME:-}"; [ "$v" != "${HOME:-}" ] || v="" ;; esac ;;
    agy) v="" ;; # #3827: agy's sign-in folder is the owner's and is never read
  esac
  [ -n "$v" ] && printf '%s' "${v%/}" | sed 's#.*/##' | goal_clean_line 100 || printf 'default'
}
goal_limit_reset() { # goal_limit_reset <marker file>: the Unix second the limit stop stated (#3819), or nothing
  sed 's/^amplihack\.recipe\.failure_class //' "$1" | jq -r '.limit_resets_at // empty | numbers | select(. >= 0 and . < 1e11) | floor' 2>/dev/null
}
# goal_class_recovery <class>: for a class that no answer from the owner
# changes, sets the caller's recovery and why and returns 0; returns 1 for
# any other class.
# shellcheck disable=SC2034 # recovery and why are the caller's locals
goal_class_recovery() {
  local h event="" login="" reset=""; h="$(goal_harness)"
  # The reason names only what the wait watches: no harness, no event.
  [ -z "$h" ] || { event="an agent step on that service in this work root makes a tool call, "; login="the ${h} login changes, "; }
  if [ -n "$h" ] && [ -n "${LIMIT_RESET:-}" ]; then reset="the limit's stated reset ($(jq -rn --argjson t "$LIMIT_RESET" '$t | todate')) comes, "
  elif [ "$h" = codex ]; then reset="the first reset that gives a Codex account room, if one is stated, comes, "; fi
  case "${1:-}" in
    service_connection) recovery=service-wait
      why="the turn failed twice before the agent started because the ${h:-agent} model service could not be reached; the run waits until ${event}guidance arrives or the owner stops it" ;;
    usage_limit) recovery=usage-limit-wait
      why="the turn failed twice before the agent started on the same usage limit; the run waits until ${login}${reset}guidance arrives or the owner stops it" ;;
    *) return 1 ;;
  esac
}
# goal_class_wait <class>: the wait for an event, not for the owner. The
# event is the hidden `recipe guidance harness-wait` (service_connection) or
# `limit-wait` (usage_limit) for the harness, run under `recipe guidance
# wait --`, so guidance and the owner's stop end the wait too. With no known
# harness, or when that command fails, the wait is for guidance alone.
# Nothing here sets a timer. The run's waiting.json gives the class and the
# service (and, for a usage limit, the account label), and no owner or
# question. Returns 0 for the next turn; when no wait can run, publishes a
# hand-off with the class and the service, asks no owner decision, and ends
# the run.
goal_class_wait() {
  local class="$1" sub=harness-wait harness waiting="" account="" out="" wrc=1 event="" cexit=""
  harness="$(goal_harness)"
  [ "$class" = usage_limit ] && sub=limit-wait && [ -n "$harness" ] && account="$(goal_harness_account)"
  case "${AMPLIHACK_RUN_DIR:-}" in
    /*) [ -d "$AMPLIHACK_RUN_DIR" ] && [ ! -L "$AMPLIHACK_RUN_DIR" ] && waiting="${AMPLIHACK_RUN_DIR%/}/waiting.json" ;;
  esac
  if [ -n "$waiting" ]; then
    jq -cn --arg r "${AMPLIHACK_RUN_ID:-}" --arg t "$GUIDE_TARGET" --arg c "$class" --arg h "$harness" --arg a "$account" \
      --arg n "$(printf '%03d' "$TURN")" --arg s "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
      '{kind:"waiting", class:$c, service:(if $h == "" then null else $h end), run_id:$r, target:$t, turn:$n, started_at:$s}
       + (if $a == "" then {} else {account:$a} end)' \
      | goal_atomic_write "$waiting" 2>"$TD/waiting-write.err" || {
        say "the ${class} wait could not write ${waiting} ($(goal_clean_line 300 < "$TD/waiting-write.err")); recipe waiting does not list this wait"
        waiting=""
      }
  fi
  goal_run_log_line "goal loop turn $(printf '%03d' "$TURN"): the run waits under class ${class} for the ${harness:-unknown} service, not for its owner"
  if [ -n "$harness" ]; then
    out="$("$AMPLIHACK_BIN" recipe guidance wait "--since=$NEWEST" ${GUIDE_TARGET:+"$GUIDE_TARGET"} \
      -- "$AMPLIHACK_BIN" recipe guidance "$sub" --harness "$harness" ${account:+${LIMIT_RESET:+"--reset-at=$LIMIT_RESET"}} 2>"$TD/class-wait.err")"; wrc=$?
    printf '%s\n' "$out" > "$TD/class-wait.json"
    event="$(printf '%s' "$out" | jq -r '.event // empty' 2>/dev/null)"; cexit="$(printf '%s' "$out" | jq -r '.exit // empty' 2>/dev/null)"
    if [ "$wrc" -eq 0 ] && [ "$event" = command ] && [ "$cexit" != 0 ]; then
      say "the ${class} wait could not watch for its event (exit ${cexit}: $(goal_clean_line 300 < "$TD/class-wait.err")); the run waits for guidance alone"
      wrc=1
    fi
  fi
  if [ "$wrc" -ne 0 ] && { [ -z "$harness" ] || [ "$event" = command ]; }; then
    out="$("$AMPLIHACK_BIN" recipe guidance wait "--since=$NEWEST" ${GUIDE_TARGET:+"$GUIDE_TARGET"} 2>>"$TD/class-wait.err")"; wrc=$?
    printf '%s\n' "$out" >> "$TD/class-wait.json"
  fi
  [ -z "$waiting" ] || rm -f -- "$waiting"
  passed_up "$wrc" "the ${class} wait after failed turn ${TURN}"
  if [ "$wrc" -eq 0 ]; then say "the ${class} wait ended ($(printf '%s' "$out" | tail -n 1 | goal_clean_line 200)); the next turn reads the state"; return 0; fi
  { printf 'Turn %03d of the auto-drive goal loop failed twice before the agent started, under class %s, for the %s service%s.\n\n' \
      "$TURN" "$class" "${harness:-unknown}" "${account:+ (account ${account})}"
    printf 'The run would wait for an event that ends this class, or for guidance, but that wait could not run here (exit %s: %s). The turn log is %s.\n' \
      "$wrc" "$(goal_clean_line 300 < "$TD/class-wait.err")" "$TD/turn.log"
  } | goal_neutralise | goal_atomic_write "$TD/end.md"
  if goal_secret_screen "$TD/end.md"; then goal_call publish "$TD/end.md" >"$TD/publish.log" 2>&1 || say "WARNING: the hand-off comment could not be published; the text is in end.md"
  else rm -f -- "$TD/end.md"; fi
  end_run handoff "turn ${TURN} failed twice under class ${class} for the ${harness:-unknown} service, and no wait for its event or for guidance could run (exit ${wrc})"
  finish 0
}
