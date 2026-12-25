#!/usr/bin/env bash
# shellcheck source-path=SCRIPTDIR
# autodrive_merge.sh: the auto-drive merge request, under GitHub's own
# conditions only (#2575, #3129). docs/reference/autodrive-goal-loop.md.
#
# The caller is the goal loop's merge action (autodrive_pr_goal.sh act merge),
# after it has checked the captured authorisation and that the head the agent
# named is the head this turn read. No agent-written text is read here. The
# merge needs the PR to be open and from this repository, its checks green or
# absent, and GitHub to accept `gh pr merge --match-head-commit <expected
# sha>`, which also enforces required reviews, branch protection and a head
# that moved on the server. Nothing here merges the base in (#1924, #3094) and
# nothing waits: a pending check is not green, and the loop's agent chooses
# to wait for it (#3109).
#
# This file only DEFINES functions; sourcing it has no other effect.
#
#   autodrive_merge_method_known <method>
#       True for the methods autodrive_merge takes: empty (the repository's
#       own choice), merge, squash or rebase. This is the one list of them
#       (#1888).
#
#   autodrive_merge_printable <text> <bytes>
#       Prints <text> with every byte outside printable ASCII replaced by '?',
#       cut at <bytes> bytes, for text this file did not write that a reason
#       or an error repeats.
#
#   autodrive_merge <pr> <expected_sha> [merge_method]
#       Reads the PR, required checks, and the allowed merge methods. If gh
#       reports no required checks, reads all checks at the reviewed SHA.
#       Revalidates the PR head before requesting a merge, then reads the
#       PR again to confirm the outcome, even if the merge call fails.
#       No retries and no waits: a pending check ends this call with
#       checks-not-green naming the pending checks, and the loop's agent
#       chooses to wait. A PR with no checks reported at all goes on to
#       GitHub's own decision. A refusal returns GitHub's reason as
#       information; it never merges the base in.
#       Prints one JSON line {"result":...,"pr":N,"expected_head":"...","reason":"..."}.
#         0  merged: GitHub reads the PR MERGED at the expected head, whether
#            before the request, after it, or after gh reported an error
#            (#2663: GitHub's merge state decides, never a later comparison)
#         2  bad arguments, or the merge-message helper failed its path checks
#         3  checks-not-green: a check failed, is still pending, or could not
#            be read; no merge attempted
#         4  refused: a cross-repository PR, a branch that conflicts with its
#            base (DIRTY), an unreadable AMPLIHACK_PUBLIC_TEXT_DENY_FILE, or
#            GitHub declined the merge or did not report it merged
#         5  not-open: the PR was not open before the merge
#         6  message-unavailable: the merge-message helper refused the title or
#            body, or found a private term in the merge text (#3678)
#         79 a gh call exited 79 (terminal refusal); passed through at once
#
# The merge subject and body come from the trusted launch-bundle copy of
# autodrive_merge_message.sh (#2056), sourced only from the absolute
# AMPLIHACK_HOME, never through a symbolic link; gh reads the body on stdin.
#
# The merge method (#1888). A repository may require merge commits, so the
# method is not fixed: the one the run was given when the repository allows
# it, otherwise the first of squash, merge and rebase that
# `gh api repos/{owner}/{repo}` reports allowed. A disallowed method is never
# used or swapped for another. The caller's string never reaches the argv: it
# selects a literal flag written here. An unsettled method is `refused` (4),
# with a reason the loop's agent reads on the next turn. Every result line
# carries `merge_method` and `merge_method_reason`.

autodrive_merge_method_known() {
  case "${1-}" in
    ""|merge|squash|rebase) return 0 ;;
    *) return 1 ;;
  esac
}

autodrive_merge_printable() {
  printf '%s' "$1" | LC_ALL=C tr -c '\040-\176' '?' | head -c "$2"
}

_autodrive_merge_pr() {
  local pr="$1" cache="$2"
  gh_rest_get "repos/$GH_REST_REPO/pulls/$pr" "$cache" \
    "type == \"object\" and .number == $pr and (.state | type == \"string\")" || {
      local rc=$?
      [ -z "${GH_READ_ERROR:-}" ] || printf '%s\n' "$GH_READ_ERROR" >&2
      return "$rc"
    }
  jq -c '
    def repo_name: (.full_name // "") | ascii_downcase;
    {state:(if .merged == true then "MERGED" else (.state | ascii_upcase) end),
     headRefOid:.head.sha, mergeStateStatus:((.mergeable_state // "unknown") | ascii_upcase),
     isCrossRepository:((.head.repo | repo_name) as $head_repo
       | $head_repo == "" or $head_repo != (.base.repo | repo_name))}
    + with_entries(select(.key == "title" or .key == "body"))
  ' "$GH_READ_BODY"
}

# A cancelled check run is failing, as in the workflow-run and expected-check
# reads: it did not pass, so it does not let the merge through.
# Only the fallback to all checks can use REST. GitHub answers which checks
# are required in the context of the PR through the required-check query.
_autodrive_merge_all_checks() {
  local pr="$1" commit="repos/$GH_REST_REPO/commits/$2" cache="$3" names="${4:-}" filter=all
  [ -z "$names" ] || filter=latest
  local rows="$GH_READ_DIR/merge-checks.jsonl" buckets out rc
  gh_rest_pages "$commit/check-runs?filter=$filter" "$cache" '
    (.check_runs | type == "array") and all(.check_runs[];
      (.name | type == "string" and length > 0) and (.status | type == "string") and
      (.conclusion | . == null or type == "string"))
  ' '
    .check_runs[] | {name, check_run:true, stuck:(.status != "completed" and (.conclusion // "") != "" and (.completed_at // "") != ""), bucket:(
      if .status != "completed" and ((.conclusion // "") == "" or (.completed_at // "") == "") then "pending"
      elif .conclusion | . == "failure" or . == "timed_out" or . == "action_required" or . == "cancelled" then "fail"
      elif .conclusion | . == "success" or . == "skipped" or . == "neutral" then "settled"
      else "pending" end)}
  ' > "$rows" || return $?
  gh_rest_pages "$commit/status" "$cache" '
    (.statuses | type == "array") and all(.statuses[];
      (.context | type == "string" and length > 0) and
      (.state | . == "success" or . == "pending" or . == "failure" or . == "error" or . == "expected"))
  ' '
    .statuses[] | {name:.context, bucket:(
      if .state == "success" then "settled"
      elif .state == "failure" or .state == "error" then "fail"
      else "pending" end)}
  ' >> "$rows" || return $?
  if [ -n "$names" ]; then # each name left in progress (#4090): 8 unfinished, 1 failed, 0 passed
    buckets="$(jq -s --argjson n "$names" '. as $r | [$n[] as $x | [$r[] | select(.name == $x)]]
      | if . == [] or any(.[]; (any(.[]; .stuck) | not) or any(.[]; .bucket == "pending")) then 8
        elif any(.[]; any(.[]; .bucket == "fail")) then 1 else 0 end' "$rows")" || return 1
    return "$buckets"
  fi
  buckets="$(jq -rs '
    if ([.[] | select(.check_run)] | group_by(.name) | any(.[]; (map(.bucket) | unique | length) > 1))
       then "ambiguous"
    elif any(.[]; .bucket == "fail") then "failed"
    elif any(.[]; .bucket == "pending") then "pending"
    else "settled" end
  ' "$rows")" || return 1
  case "$buckets" in
    ambiguous)
      # The PR rollup distinguishes identical names by workflow and event,
      # which the check-run response does not include.
      out="$(gh pr checks "$pr" 2>"$GH_READ_DIR/merge-checks.err")"; rc=$?
      printf '%s' "$out"
      if [ "$rc" -eq 1 ] && [ -z "$out" ] &&
        grep -qF 'no checks reported' "$GH_READ_DIR/merge-checks.err"; then return 0; fi
      return "$rc" ;;
    failed) return 1 ;;
    pending)
      jq -r 'select(.bucket == "pending") | [.name, .bucket] | @tsv' "$rows" || return 1
      return 8 ;;
    settled) return 0 ;;
    *) return 1 ;;
  esac
}

autodrive_merge() (
  local -x LC_ALL=C
  local pr="${1:-}" sha="${2:-}" given="${3:-}" mm state rc vrc out errf json="" subject ms
  local method="" method_reason="" allow_merge="" allow_squash="" allow_rebase="" allows=""
  local api_rc api_err parsed shown lib tools slug cache="" scratch="${TMPDIR:-/tmp}" found prc
  # The shared reader consumes these dynamically scoped settings.
  # shellcheck disable=SC2034
  local GH_READ_DIR GH_READ_ONCE=true GH_GOAL_PID="" GH_REST_HOST="" GH_REST_REPO=""
  _autodrive_merge_emit() { # <result> <reason>
    jq -cn --arg r "$1" --argjson pr "$pr" --arg sha "$sha" --arg why "$2" \
      --arg mm "$method" --arg mmr "$method_reason" \
      '{result:$r,pr:$pr,expected_head:$sha,reason:$why,merge_method:$mm,merge_method_reason:$mmr}'
  }
  # _autodrive_merge_unsettled <reason>: the merge method could not be settled,
  # so no merge is requested and the PR is handed off. The caller returns 4.
  _autodrive_merge_unsettled() {
    method_reason="$1"
    _autodrive_merge_emit refused "the merge method could not be settled: $1"
  }
  # _autodrive_merge_pending <gh pr checks output>: checks-not-green naming
  # the pending checks with control characters removed and cut at 300 bytes.
  _autodrive_merge_pending() {
    local names
    names="$(printf '%s\n' "$1" | awk -F '\t' '$2 == "pending" { print $1 }' \
      | tr '\n' ',' | tr -d '\000-\037\177' | sed 's/,$//; s/,/, /g' | head -c 300)"
    _autodrive_merge_emit checks-not-green "checks are still pending at ${sha} (${names:-required checks}); nothing was merged, and the loop can wait for them"
  }
  if { [ "$#" -ne 2 ] && [ "$#" -ne 3 ]; } || ! [[ "$pr" =~ ^[1-9][0-9]{0,9}$ ]] || ! [[ "$sha" =~ ^([0-9a-f]{40}|[0-9a-f]{64})$ ]]; then
    echo "ERROR: autodrive_merge: expected <pr> (a positive integer), <expected_sha> (40 or 64 lowercase hex characters) and an optional <merge_method>" >&2
    return 2
  fi
  case "${AMPLIHACK_HOME:-}" in
    /*) ;;
    *) echo "ERROR: autodrive_merge: AMPLIHACK_HOME is not the absolute launch-bundle home (#2056)" >&2; return 2 ;;
  esac
  mm="${AMPLIHACK_HOME}/amplifier-bundle/tools/autodrive_merge_message.sh"
  if [ ! -f "$mm" ] || [ -L "$mm" ]; then
    echo "ERROR: autodrive_merge: the trusted autodrive_merge_message.sh is missing or a symbolic link (#2056)" >&2
    return 2
  fi
  # shellcheck source=autodrive_merge_message.sh
  . "$mm" || { echo "ERROR: autodrive_merge: cannot load autodrive_merge_message.sh (#2056)" >&2; return 2; }
  tools="${mm%/*}"
  for lib in autodrive_goal_lib.sh workflow_github_repo.sh workflow_gh_retry.sh; do
    if [ ! -f "$tools/$lib" ] || [ -L "$tools/$lib" ]; then
      printf 'ERROR: autodrive_merge: cannot load %s from the launch bundle\n' "$lib" >&2
      return 2
    fi
    # shellcheck source=/dev/null
    . "$tools/$lib" || return 2
  done
  umask 077
  if goal_private_dir_ok "${AUTODRIVE_STATE_DIR:-}"; then
    scratch="$AUTODRIVE_STATE_DIR"
    cache="$(goal_ci_cache_dir "$scratch")" || cache=""
  fi
  GH_READ_DIR="$(mktemp -d "$scratch/merge-rest.XXXXXX")" || return 2
  trap 'gh_goal_cancel; rm -rf -- "$GH_READ_DIR"' EXIT
  trap 'exit 129' HUP; trap 'exit 130' INT; trap 'exit 143' TERM

  # _autodrive_merge_at_head <PR JSON>: true only when GitHub reads
  # the PR MERGED and its head is the expected head (#2663).
  _autodrive_merge_at_head() {
    [ "$(printf '%s' "$1" | jq -r 'select(.state == "MERGED") | .headRefOid // empty | strings' 2>/dev/null)" = "$sha" ]
  }

  slug="$(goal_github_pr_repo "${AUTODRIVE_GUIDANCE_TARGET:-}" "$pr")" || slug=""
  gh_rest_repo_context "$slug"; rc=$?
  if [ "$rc" -eq 0 ]; then
    local -x GH_REPO="$GH_REST_HOST/$GH_REST_REPO"
    json="$(_autodrive_merge_pr "$pr" "$cache")"; rc=$?
  fi
  case "$rc" in 75|79) return "$rc" ;; esac
  state=""
  [ "$rc" -eq 0 ] && state="$(printf '%s' "$json" | jq -r '.state // empty' 2>/dev/null)"
  if [ "$rc" -eq 0 ] && _autodrive_merge_at_head "$json"; then
    _autodrive_merge_emit merged "GitHub already reads the PR merged at the expected head; no merge request made"
    return 0
  fi
  if [ "$rc" -ne 0 ] || [ "$state" != OPEN ]; then
    _autodrive_merge_emit not-open "the PR state read before the merge was '${state:-unreadable}' (gh exit ${rc})"
    return 5
  fi
  # A cross-repository PR, or one whose field is missing or null, is refused.
  if [ "$(printf '%s' "$json" | jq -r '.isCrossRepository | tostring' 2>/dev/null)" != false ]; then
    _autodrive_merge_emit refused "the PR is not a same-repository PR (isCrossRepository is not exactly false); it is never merged here"
    return 4
  fi

  # Checks are read once; a pending check is a wait for the next wake, never
  # a poll here (#2575 B2). A PR with no checks at all is not refused for
  # that reason: GitHub's branch protection decides (#2575 minor 3).
  # gh's "no checks" message is read from stderr only, and only when stdout
  # lists no checks: check names come from the PR's own workflows, so a
  # failing check named "no checks reported" must stay a failing check.
  errf="$GH_READ_DIR/required-checks.err"
  out="$(gh pr checks "$pr" --required 2>"$errf")"; rc=$?
  [ "$rc" -eq 79 ] && return 79
  if [ "$rc" -ne 0 ] && [ "$rc" -ne 8 ] && [ -z "$out" ] && grep -qF 'no required checks reported' "$errf"; then
    out="$(_autodrive_merge_all_checks "$pr" "$sha" "$cache")"; rc=$?
    case "$rc" in 75|79) return "$rc" ;; esac
  elif [ "$rc" -eq 8 ]; then # gh judges by status; a concluded check is finished (#4090)
    _autodrive_merge_all_checks "$pr" "$sha" "$cache" "$(printf '%s' "$out" \
      | jq -Rsc 'split("\n") | map(split("\t") | select(.[1] == "pending") | .[0])')"; rc=$?
    case "$rc" in 75|79) return "$rc" ;; esac
  fi
  case "$rc" in
    0) ;;
    8) _autodrive_merge_pending "$out"; return 3 ;;
    *) _autodrive_merge_emit checks-not-green "checks are failing or unreadable (gh exit ${rc})"; return 3 ;;
  esac

  ms="$(printf '%s' "$json" | jq -r '.mergeStateStatus // empty | strings' 2>/dev/null)"
  if [ "$ms" = DIRTY ]; then
    _autodrive_merge_emit refused "the branch conflicts with its base (mergeStateStatus DIRTY); nothing was merged"
    return 4
  fi

  if ! subject="$(autodrive_merge_subject "$json" "$pr")" || ! autodrive_merge_body "$json"; then
    _autodrive_merge_emit message-unavailable "the PR title or body could not be read into a merge message (#2056)"
    return 6
  fi

  # The merge method (#1888), settled only now, so every earlier end makes no
  # repository call. Past this case it is one of three literals, safe to name.
  # The text refused here is the caller's own: it is cut to 32 bytes of
  # printable ASCII, so no newline or escape sequence travels on; quotes stay
  # data, because the reason is a JSON string.
  if ! autodrive_merge_method_known "$given"; then
    shown="$(autodrive_merge_printable "$given" 32)"
    _autodrive_merge_unsettled "the run was given '${shown}', which is not merge, squash or rebase"
    return 4
  fi
  # One read of the repository's own settings. An explicit method is checked
  # against it too: GitHub refuses a method the repository disallows, so a run
  # that was given one is handed off with the reason rather than sent to a
  # certain refusal. gh's standard error still reaches this step's log, as
  # before; when the read fails, its first line that is not blank, made
  # printable and cut at 200 bytes, follows the exit status in the reason, so
  # the hand-off says why (a 403, a missing scope), not only that it failed.
  gh_rest_get "repos/$GH_REST_REPO" "$cache" 'type == "object"'; api_rc=$?
  case "$api_rc" in 75|79) return "$api_rc" ;; esac
  if [ "$api_rc" -ne 0 ]; then
    api_err="${GH_READ_ERROR:-}"
    if [ -s "$GH_READ_DIR/gh.err" ]; then
      printf '%s\n' "$api_err" >&2
      awk 'NF { printf "%s", $0; exit }' "$GH_READ_DIR/gh.err" > "$GH_READ_DIR/merge-settings.err"
      api_err="$(gh_sanitize_stderr "$GH_READ_DIR/merge-settings.err")"
    elif [ "$GH_READ_STATUS" = 200 ] || [ "$GH_READ_STATUS" = 304 ]; then
      printf '%s\n' "$api_err" >&2
    else
      api_err=""
    fi
    shown="$(autodrive_merge_printable "$api_err" 200)"
    _autodrive_merge_unsettled "the repository's allowed methods could not be read (gh exit ${api_rc}${shown:+: ${shown}})"
    return 4
  fi
  parsed="$(jq -r '[.allow_merge_commit, .allow_squash_merge, .allow_rebase_merge]
    | select(all(.[]; type == "boolean")) | @tsv' "$GH_READ_BODY")"
  if [ -z "$parsed" ]; then
    _autodrive_merge_unsettled "the repository's allowed methods did not read as three true or false values"
    return 4
  fi
  read -r allow_merge allow_squash allow_rebase <<<"$parsed"
  allows="merge commits ${allow_merge}, squash ${allow_squash}, rebase ${allow_rebase}"
  if [ -n "$given" ]; then
    case "$given" in
      merge)  [ "$allow_merge" = true ] && method=merge ;;
      squash) [ "$allow_squash" = true ] && method=squash ;;
      rebase) [ "$allow_rebase" = true ] && method=rebase ;;
    esac
    if [ -z "$method" ]; then
      _autodrive_merge_unsettled "the run was given '${given}', which this repository does not allow (${allows})"
      return 4
    fi
    method_reason="the run was given the merge method '${method}', and the repository allows it"
  else
    # Squash wherever the repository allows it, then a merge commit, then
    # rebase. A method it disallows is never put in another's place.
    if [ "$allow_squash" = true ]; then method=squash
    elif [ "$allow_merge" = true ]; then method=merge
    elif [ "$allow_rebase" = true ]; then method=rebase
    else
      _autodrive_merge_unsettled "the repository allows no merge method (${allows})"
      return 4
    fi
    method_reason="no merge method was given to the run, so '${method}' was taken: the first of squash, a merge commit and rebase that this repository allows (${allows})"
  fi

  # Even an unchanged PR needs a request here. A 304 confirms the paired
  # response, and --match-head-commit protects the gap after the GET.
  json="$(_autodrive_merge_pr "$pr" "$cache")"; rc=$?
  case "$rc" in 75|79) return "$rc" ;; esac
  if [ "$rc" -ne 0 ] || ! jq -e --arg head "$sha" '.headRefOid == $head' <<< "$json" >/dev/null; then
    _autodrive_merge_emit refused "the PR did not read at the expected head immediately before the merge"
    return 4
  fi
  # Private terms in the merge text (#3678); unset or empty runs nothing.
  if [ -n "${AMPLIHACK_PUBLIC_TEXT_DENY_FILE:-}" ]; then
    found="$(autodrive_merge_public_text "$subject" "$MERGE_BODY" "$(jq -r '(.body // "") | tostring' <<< "$json")")"; prc=$?
    case "$prc" in
      0) ;;
      1) _autodrive_merge_emit message-unavailable "$found"; return 6 ;;
      *) _autodrive_merge_emit refused "$found"; return 4 ;;
    esac
  fi

  # The flag is a literal of this file, chosen by the method settled above. A
  # merge commit takes the same cut message as a squash (#2056); a rebase
  # writes no commit of its own, so it takes neither and is piped no body.
  case "$method" in
    squash) printf '%s' "$MERGE_BODY" | gh pr merge "$pr" --squash --match-head-commit "$sha" --subject "$subject" --body-file - ;;
    merge)  printf '%s' "$MERGE_BODY" | gh pr merge "$pr" --merge --match-head-commit "$sha" --subject "$subject" --body-file - ;;
    rebase) printf '' | gh pr merge "$pr" --rebase --match-head-commit "$sha" ;;
  esac
  rc="${PIPESTATUS[1]}"
  [ "$rc" -eq 79 ] && return 79
  if [ "$rc" -ne 0 ]; then
    # Read the PR once more. GitHub may have merged it even though gh exited
    # non-zero; merged at the expected head is merged, whatever the base now
    # reads (#2663). Otherwise it is refused, with the merge state GitHub
    # reads as information for the loop's agent.
    json="$(_autodrive_merge_pr "$pr" "$cache")"; vrc=$?
    case "$vrc" in 75|79) return "$vrc" ;; esac
    ms=""
    if [ "$vrc" -eq 0 ]; then
      if _autodrive_merge_at_head "$json"; then
        _autodrive_merge_emit merged "GitHub reads the PR merged at the expected head although gh exited ${rc}; report cut from the merge body: ${MERGE_REPORT_CUT:-no}"
        return 0
      fi
      ms="$(printf '%s' "$json" | jq -r '.mergeStateStatus // empty | strings' 2>/dev/null)"
    fi
    _autodrive_merge_emit refused "GitHub declined the merge at the expected head (gh exit ${rc}; mergeStateStatus ${ms:-unreadable})"
    return 4
  fi

  json="$(_autodrive_merge_pr "$pr" "$cache")"; rc=$?
  case "$rc" in 75|79) return "$rc" ;; esac
  if [ "$rc" -ne 0 ] || ! _autodrive_merge_at_head "$json"; then
    state="$(printf '%s' "$json" | jq -r '.state // empty | strings' 2>/dev/null)"
    _autodrive_merge_emit refused "the merge request returned but the PR does not read MERGED at the expected head (state '${state:-unreadable}')"
    return 4
  fi
  _autodrive_merge_emit merged "merged at the expected head; report cut from the merge body: ${MERGE_REPORT_CUT:-no}"
  return 0
)
