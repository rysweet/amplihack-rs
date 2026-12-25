#!/usr/bin/env bash
# CI policy, head checks and wait reporting for the pull request goal.
# Sourced by workflow_gh_retry.sh, which supplies the paged REST reads.

# Read both sources of required-check policy, preserving known requirements
# when one source is unreadable. Return the policy in GH_BRANCH_POLICY.
gh_read_branch_policy() {
  local repo="$1" base="$2" cache="$3"
  local required='[]' policy_error="" strict=null strict_source="" strict_error="" rules_read=false
  local check_fields base_path rules protection protection_source classic_endpoint classic_error classic_strict rc
  GH_BRANCH_POLICY=""
  # shellcheck disable=SC2016
  check_fields='
    def context: type == "string" and length > 0;
    def app_id: . == null or . == -1 or (type == "number" and . > 0 and floor == .);
    def source: if . == -1 then null else . end;
    def classic($branch):
      select((.strict | type) == "boolean" or ($branch and .strict == null))
      | select((.contexts | type == "array") or (.checks | type == "array"))
      | select((.contexts | . == null or (type == "array" and all(.[]; context)))
           and (.checks | . == null or (type == "array" and all(.[]; (.context | context) and (.app_id | app_id)))))
      | [(.checks // [])[] | {name:.context, app_id:(.app_id | source)}
          + (if $branch and (has("app_id") | not) then {source_known:false} else {} end)] as $checks
      | {strict, required:($checks + [(.contexts // [])[] as $name
          | select(all($checks[]; .name != $name)) | {name:$name, app_id:null}
          + (if $branch then {source_known:false} else {} end)])};
  '
  if [ -n "$base" ] && [[ "$base" != -* ]] && git check-ref-format "refs/heads/$base" >/dev/null 2>&1; then
    base_path="$(jq -nr --arg base "$base" '$base | @uri')"
    gh_rest_pages "repos/$repo/rules/branches/$base_path" "$cache" \
      'type == "array" and all(.[]; (.type | type == "string"))' \
      '.[] | select(.type == "required_status_checks" or .type == "workflows")' > "$GH_READ_DIR/rules.jsonl"; rc=$?
    case "$rc" in 75|79) return "$rc" ;; esac
    if [ "$rc" -eq 0 ] && rules="$(jq -sce "$check_fields"'
      [.[] | select(.type == "required_status_checks")] as $status_rules
      | select(all($status_rules[]; .parameters.required_status_checks
        | type == "array" and all(.[]; (.context | context) and (.integration_id | app_id))))
      | {strict:any($status_rules[]; .parameters.strict_required_status_checks_policy == true),
         required:[$status_rules[].parameters.required_status_checks[] | {name:.context, app_id:(.integration_id | source)}],
         workflows:any(.[]; .type == "workflows")}
    ' "$GH_READ_DIR/rules.jsonl" 2>/dev/null)"; then
      rules_read=true
      required="$(jq -c '.required' <<< "$rules")"
      if jq -e '.strict' <<< "$rules" >/dev/null; then strict=true; strict_source=rules; fi
      if jq -e '.workflows' <<< "$rules" >/dev/null; then
        policy_error="required workflow results cannot be verified from check runs and commit statuses"
      fi
    else policy_error="rules endpoint: ${GH_READ_ERROR:-unreadable response}"; fi
    protection=""; protection_source=protection
    classic_endpoint="repos/$repo/branches/$base_path/protection/required_status_checks"
    gh_rest_get "$classic_endpoint" "$cache" 'type == "object"'; rc=$?
    case "$rc" in 75|79) return "$rc" ;; esac
    if [ "$rc" -ne 0 ] || ! protection="$(jq -sce "$check_fields"'
      select(length == 1) | .[0] | objects | classic(false)
    ' "$GH_READ_BODY" 2>/dev/null)"; then
      protection=""
      case "$GH_READ_STATUS:${GH_READ_ERROR% }" in
        '404:gh: Branch not protected (HTTP 404)'|'404:gh: Required status checks not enabled (HTTP 404)')
          # Both answers are kept for the rest of the run: later readings
          # reuse them with no request. Any other answer is read again.
          gh_rest_keep "$classic_endpoint" "$cache" ||
            printf '%s\n' 'WARNING: the classic protection answer could not be kept; the next reading asks again' >&2
          protection='{"strict":false,"required":[]}'
          protection_source="rules (no strict status check rule)" ;;
        *)
          classic_error="${GH_READ_ERROR:-unreadable response}"
          # The administration endpoint may return a generic 404 to a
          # non-admin. The regular branch object can still list the checks.
          gh_rest_get "repos/$repo/branches/$base_path" "$cache" 'type == "object"'; rc=$?
          case "$rc" in 75|79) return "$rc" ;; esac
          if [ "$rc" -eq 0 ] && protection="$(jq -sce "$check_fields"'
            select(length == 1) | .[0] | objects | select(.protected | type == "boolean")
            | if .protected == false or .protection.enabled == false or
                 .protection.required_status_checks.enforcement_level == "off" then
                {strict:false, required:[]}
              else .protection.required_status_checks | objects | classic(true) end
          ' "$GH_READ_BODY" 2>/dev/null)"; then
            protection_source=branch
          else
            policy_error="${policy_error:+$policy_error; }classic protection: $classic_error; branch policy: ${GH_READ_ERROR:-unreadable response}"
          fi ;;
      esac
    fi
    if [ -n "$protection" ]; then
      required="$(jq -c --argjson rules "$required" '$rules + .required' <<< "$protection")"
      if [ "$strict" != true ]; then
        classic_strict="$(jq -r '.strict' <<< "$protection")"
        if [ "$classic_strict" = null ]; then
          strict_error="the branch policy did not report strict status checks"
        elif [ "$classic_strict" = true ] || [ "$rules_read" = true ]; then
          strict="$classic_strict"; strict_source="$protection_source"
        fi
      fi
    fi
  else policy_error="the base name was refused"; fi
  GH_BRANCH_POLICY="$(jq -cn --argjson required "$required" --arg error "$policy_error" \
    --argjson strict "$strict" --arg source "$strict_source" --arg strict_error "${policy_error:+$policy_error${strict_error:+; }}$strict_error" '
    {required:($required | unique), error:$error,
     strict_status_checks:$strict, strict_source:(if $source == "" then null else $source end),
     strict_unreadable:(if $strict == null then $strict_error else null end)}')"
}

# Compare the current policy with the policy used for the scan. Callers
# verifying a pass expect a complete policy (an empty error).
gh_verify_branch_policy() {
  gh_read_branch_policy "$1" "$2" "$3" || return $?
  jq -e --argjson required "$4" --argjson strict "$5" --arg error "${6:-}" '
    .error == $error and .required == ($required | unique) and .strict_status_checks == $strict
  ' <<< "$GH_BRANCH_POLICY" >/dev/null
}

# The PR body is scoped to the head the caller is verifying.
gh_rest_pr() {
  gh_rest_get "repos/$1/pulls/$2" "$3" \
    'def sha: type == "string" and test("^([0-9a-f]{40}|[0-9a-f]{64})$");
     (.head.sha | sha) and (.base.sha | sha) and (.base.ref | type == "string" and length > 0)' "$4"
}

gh_pr_base_matches() {
  jq -e --arg ref "$1" --arg sha "$2" '.base.ref == $ref and .base.sha == $sha' "$GH_READ_BODY" >/dev/null
}

_gh_read_actions_attempts() {
  local repo="$1" head="$2" cache="$3" aggregate="$4" runs="$GH_READ_DIR/workflow-runs.jsonl"
  local matched
  gh_rest_pages "repos/$repo/actions/runs?head_sha=$head" "$cache" '
    (.workflow_runs | type == "array") and all(.workflow_runs[];
      (.id | type == "number" and . > 0 and floor == .) and
      (.run_attempt | type == "number" and . >= 1 and floor == .) and
      (.status | type == "string"))
  ' '.workflow_runs[] | {id, head_sha, check_suite_id, run_attempt, status}' > "$runs" || return $?
  matched="$(jq -csr --arg head "$head" --slurpfile summary "$aggregate" '
    . as $runs
    | ($summary[0].actions | map(.suite_id) | unique) as $suites
    | $suites | map(. as $suite | {
        suite:($suite | if type == "number" and . > 0 and floor == . then . else null end),
        runs:[$runs[] | select(.head_sha == $head and .check_suite_id == $suite)]})
    | map(select(.suite == null or (.runs | length) != 1)) as $unmatched
    | if ($unmatched | length) == 0 then map(.runs[0])
      else "no unique workflow run for check suites: " +
        ($unmatched[:20] | map(.suite // "missing or invalid ID") | join(", ")) +
        (if ($unmatched | length) > 20 then ", and \(($unmatched | length) - 20) more" else "" end)
      end
  ' "$runs" 2>/dev/null)" || {
    GH_READ_ERROR="the workflow runs and check suites could not be compared"
    return 1
  }
  case "$matched" in
    '['*) printf '%s\n' "$matched" ;;
    *) GH_READ_ERROR="$matched"; return 1 ;;
  esac
}

_gh_compare_actions_attempts() {
  local current="$GH_READ_DIR/current-attempts.json" rc
  GH_EXECUTION_STATE=unverified
  GH_EXECUTION_DETAIL="the current GitHub Actions workflow runs could not be revalidated"
  _gh_read_actions_attempts "$@" > "$current" || {
    rc=$?
    case "$rc" in 75|79) return "$rc" ;; esac
    GH_EXECUTION_DETAIL="$GH_EXECUTION_DETAIL: ${GH_READ_ERROR:-unreadable response}"
    [ -z "${GH_READ_DEFERRED_ERROR:-}" ] && return 0
    return "$rc"
  }
  if cmp -s "$GH_READ_DIR/attempts.json" "$current"; then
    GH_EXECUTION_STATE=verified
    GH_EXECUTION_DETAIL=""
  else
    GH_EXECUTION_STATE=pending
    GH_EXECUTION_DETAIL="a GitHub Actions workflow changed during attempt verification"
  fi
}

# The check-runs endpoint can still serve the previous attempt's jobs while
# Actions has a rerun queued. Verify the workflow state independently and
# match check-run IDs and conclusions to the current attempt after it completes.
_gh_verify_actions_checks() {
  local repo="$1" head="$2" cache="$3" aggregate="$4" run attempt suite rc
  local attempts="$GH_READ_DIR/attempts.json"
  local reruns="$GH_READ_DIR/reruns.tsv" jobs="$GH_READ_DIR/attempt-jobs.jsonl"
  GH_EXECUTION_STATE=unverified
  GH_EXECUTION_DETAIL="the current GitHub Actions workflow runs could not be verified"
  _gh_read_actions_attempts "$repo" "$head" "$cache" "$aggregate" > "$attempts" || {
    rc=$?
    case "$rc" in 75|79) return "$rc" ;; esac
    GH_EXECUTION_DETAIL="$GH_EXECUTION_DETAIL: ${GH_READ_ERROR:-unreadable response}"
    [ -z "${GH_READ_DEFERRED_ERROR:-}" ] && return 0
    return "$rc"
  }
  if jq -e 'any(.[]; .status != "completed")' "$attempts" >/dev/null; then
    GH_EXECUTION_STATE=pending
    GH_EXECUTION_DETAIL="a GitHub Actions workflow for the checks is still running or queued"
    return 0
  fi
  jq -r '.[] | select(.run_attempt > 1) | [.id, .run_attempt, .check_suite_id] | @tsv' \
    "$attempts" > "$reruns" || return 0
  while IFS=$'\t' read -r run attempt suite; do
    GH_EXECUTION_DETAIL="the check runs for suite $suite could not be matched to GitHub Actions run $run attempt $attempt"
    gh_rest_pages "repos/$repo/actions/runs/$run/attempts/$attempt/jobs" "$cache" '
      .jobs | type == "array"
    ' '.jobs[] | objects
      | select(.status == "completed" or ((.conclusion // "") != "" and (.completed_at // "") != ""))
      | {url:(.check_run_url | strings | ascii_downcase), conclusion:(.conclusion | strings)}' > "$jobs" || {
      rc=$?
      case "$rc" in 75|79) return "$rc" ;; esac
      GH_EXECUTION_DETAIL="$GH_EXECUTION_DETAIL: ${GH_READ_ERROR:-unreadable response}"
      [ -z "${GH_READ_DEFERRED_ERROR:-}" ] && return 0
      return "$rc"
    }
    jq -es --arg repo "$repo" --argjson suite "$suite" --slurpfile summary "$aggregate" '
      . as $jobs
      | all($summary[0].actions[] | select(.suite_id == $suite);
          .id != null and ({url:("https://api.github.com/repos/\($repo)/check-runs/\(.id)" | ascii_downcase),
                            conclusion} | IN($jobs[])))
    ' "$jobs" >/dev/null || return 0
  done < "$reruns"
  if [ -s "$reruns" ]; then
    # Pinned jobs remain readable after another attempt queues. Check all
    # matched runs again after the jobs reads, before accepting their IDs.
    _gh_compare_actions_attempts "$repo" "$head" "$cache" "$aggregate"
    return $?
  fi
  GH_EXECUTION_STATE=verified
  GH_EXECUTION_DETAIL=""
}

_gh_checks_with_execution() {
  jq -c --arg state "$GH_EXECUTION_STATE" --arg detail "$GH_EXECUTION_DETAIL" '
    del(.actions)
    | if $state == "verified" then .
      else . + {state:$state, execution_detail:$detail}
        | {name:"GitHub Actions workflow execution", state:$state, link:"", elapsed:""} as $execution
        | .counts.total += 1
        | .checks = ([$execution] + .checks)[:200]
        | .counts[$state] += 1
      end
  ' "$1"
}

# Revalidate the Actions attempts from the last check scan after policy and
# PR reads. A same-head rerun can queue while those reads are in flight.
gh_revalidate_actions_checks() {
  local result="$4" updated="$GH_READ_DIR/revalidated-ci.json"
  [ "$GH_EXECUTION_STATE" = verified ] || return 0
  _gh_compare_actions_attempts "$1" "$2" "$3" "$GH_READ_DIR/checks-summary.json" || return $?
  if [ "$GH_EXECUTION_STATE" != verified ]; then
    _gh_checks_with_execution "$result" > "$updated" && mv -- "$updated" "$result"
  fi
}

# gh_head_checks <owner/repo> <sha> <cache_dir> <required_checks_json> <required_only> <policy_error>
# Requirements are {name, app_id}, with source_known:false when the branch
# policy supplies the name alone. A missing required check and a head with
# no reported checks are pending. The display is capped separately from counts.
gh_head_checks() {
  local commit="repos/$1/commits/$2" cache="$3" required="$4" required_only="$5" policy_error="$6"
  local rows="$GH_READ_DIR/checks.jsonl" aggregate="$GH_READ_DIR/checks-summary.json"
  GH_EXECUTION_STATE=""
  gh_rest_pages "$commit/check-runs" "$cache" '
    (.check_runs | type == "array") and all(.check_runs[];
      (.name | type == "string" and length > 0) and (.status | type == "string") and
      (.conclusion | . == null or type == "string"))
  ' '
    .check_runs[] | {name, app_id:.app.id, link:(.html_url // .details_url // "" | gsub("[[:cntrl:]]"; "")),
      actions:(if .app.slug == "github-actions" then {id, suite_id:.check_suite.id, conclusion} else null end), state:(
      if .conclusion == null or
        (.status != "completed" and (.conclusion == "" or (.completed_at // "") == "")) then "pending"
      elif .conclusion == "success" then "pass"
      elif .conclusion == "skipped" or .conclusion == "neutral" then "skipping"
      elif .conclusion == "cancelled" then "cancel"
      else "fail" end
    )}
  ' > "$rows" || return $?
  gh_rest_pages "$commit/status" "$cache" '
    (.statuses | type == "array") and all(.statuses[];
      (.context | type == "string" and length > 0) and
      (.state | . == "success" or . == "pending" or . == "failure" or . == "error"))
  ' '
    .statuses[] | {name:.context, app_id:null, legacy_status:true, link:(.target_url // "" | gsub("[[:cntrl:]]"; "")), state:(
      if .state == "success" then "pass" elif .state == "pending" then "pending" else "fail" end
    )}
  ' >> "$rows" || return $?
  jq -c -s --argjson required "$required" --argjson required_only "$required_only" --arg policy_error "$policy_error" '
    def matches($check): .name == $check.name and (.app_id == null or .app_id == $check.app_id);
    def has_unattributed_status($checks):
      . as $need | any($checks[]; .legacy_status and .name == $need.name);
    . as $all
    | [$required[] | . as $need | select(all($all[]; . as $check | $need | matches($check) | not))] as $missing
    | [$missing[] | select(has_unattributed_status($all) | not) | . + {state:"pending", link:""}] as $absent
    | ([$all[] | . as $check
        | [$required[] | select(matches($check))] as $matches
        | ([$required[] | select(.app_id != null and has_unattributed_status([$check])) | .app_id] | unique) as $expected_apps
        | select(($required | length) == 0 or ($required_only | not) or $policy_error != "" or
                 ($matches | length) > 0 or ($expected_apps | length) > 0)
        | if .state == "pending" then .
          elif ($expected_apps | length) > 0 then
            . + {observed_state:.state, state:(if .state == "fail" then "fail" else "unverified" end),
                 unverified_reason:"status_app_unverified", expected_app_ids:$expected_apps}
          elif any($matches[]; .source_known == false) then
            . + {observed_state:.state, state:"unverified", unverified_reason:"required_app_unreadable"}
          elif .state == "skipping" and ($matches | length) > 0 then
            . + {unverified_reason:"skipped_or_neutral"}
          else . end]
       + $absent
       | map(del(.legacy_status) + {elapsed:""})) as $checks
    | ($checks | group_by(.state) | map({key:.[0].state, value:length}) | from_entries) as $n
    | (if ($n.pass // 0) == 0 then
         $checks | map(if .state == "skipping" then . + {unverified_reason:"skipped_or_neutral"} else . end)
       else $checks end) as $display
    | [$display[] | select(.unverified_reason)] as $unverified
    | {checks:($display[:200] | map(del(.actions))), unverified_checks:($unverified[:200] | map(del(.actions))),
       actions:[$checks[] | select(.state == "pass" or .state == "fail" or .state == "cancel") | .actions | objects],
       missing_required:($absent | length > 0),
       required_error:(if $policy_error == "" then null else $policy_error end),
       counts:{total:($checks | length), passed:($n.pass // 0), unverified:($unverified | length),
        failing:(($n.fail // 0) + ($n.cancel // 0)), pending:($n.pending // 0), skipped:($n.skipping // 0)}}
    | .state = (if .counts.total == 0 or .counts.pending > 0 then "pending"
        elif .counts.failing > 0 then "failed"
        elif .counts.unverified > 0 or $policy_error != "" then "unverified" else "passed" end)
  ' "$rows" > "$aggregate" || return $?
  if jq -e '(.state == "passed" or .state == "failed") and (.actions | length > 0)' "$aggregate" >/dev/null; then
    _gh_verify_actions_checks "$1" "$2" "$cache" "$aggregate" || return $?
    _gh_checks_with_execution "$aggregate"
  else
    jq -c 'del(.actions)' "$aggregate"
  fi
}

# One pause of a CI wait, for <aggregate> <seconds>. It records which checks
# keep the wait waiting, one line each time the set of pending names changes,
# or that no check is reported yet (#3628). The caller owns `waiting`, the
# last line recorded.
gh_ci_wait_sleep() {
  local names
  if names="$(jq -r 'if .checks == [] then "waiting: no check is reported yet"
      else [.checks[] | select(.state == "pending") | .name | tostring
        | gsub("[[:cntrl:]]"; " ") | .[0:120]] | unique
        | if . == [] then "" else "waiting on pending checks: " + join(", ") end end' "$1")" &&
    [ "$names" != "$waiting" ]; then
    waiting="$names"
    [ -z "$names" ] || printf '%s\n' "$names" >&2
  fi
  gh_goal_command sleep "$2"
}
