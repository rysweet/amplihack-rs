#!/usr/bin/env bash
# autodrive_merge_checks.sh: the reading of a head's check records, sourced by
# autodrive_merge.sh. It only DEFINES functions.

# _autodrive_merge_unread <exit> <names>: the exit for check records that could
# not be read. Asked about pending names (#4090), an unread record leaves them
# pending (8), so that it does not come out as a failed check.
_autodrive_merge_unread() {
  case "$1" in 75|79) return "$1" ;; esac
  [ -z "$2" ] || return 8
  return "$1"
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
  ' > "$rows" || { _autodrive_merge_unread "$?" "$names"; return; }
  gh_rest_pages "$commit/status" "$cache" '
    (.statuses | type == "array") and all(.statuses[];
      (.context | type == "string" and length > 0) and
      (.state | . == "success" or . == "pending" or . == "failure" or . == "error" or . == "expected"))
  ' '
    .statuses[] | {name:.context, bucket:(
      if .state == "success" then "settled"
      elif .state == "failure" or .state == "error" then "fail"
      else "pending" end)}
  ' >> "$rows" || { _autodrive_merge_unread "$?" "$names"; return; }
  if [ -n "$names" ]; then # each name left in progress (#4090): 8 unfinished, 1 failed, 0 passed
    buckets="$(jq -s --argjson n "$names" '. as $r | [$n[] as $x | [$r[] | select(.name == $x)]]
      | if . == [] or any(.[]; (any(.[]; .stuck) | not) or any(.[]; .bucket == "pending")) then 8
        elif any(.[]; any(.[]; .bucket == "fail")) then 1 else 0 end' "$rows")" || return 8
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
