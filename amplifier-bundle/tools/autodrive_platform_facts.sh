#!/usr/bin/env bash
# shellcheck source-path=SCRIPTDIR
# autodrive_platform_facts.sh — the merge round's platform facts for one pull
# request, measured here so that no agent decides them (#1517, #1518).
#
# Usage: bash autodrive_platform_facts.sh [pr-number]
#   Run from inside the repository; gh resolves {owner}/{repo} from it. With
#   no usable number, the current branch's pull request is used.
#
# Prints ONE JSON line, always, and exits 0:
#   {"pr","state","is_draft","mergeable","merge_state","review_decision",
#    "head_sha","base_ref","unresolved_threads",
#    "required_approvals","approval_blocker","approval_status","approval_source"}
# Every value is a fixed token, digits, a hex SHA, or a branch name of
# [A-Za-z0-9._/-]. Anything else is reported as unreadable, never passed on.
#
# Criterion 6, reviews and approvals (#1518)
# ------------------------------------------
# approval_status is MET, NOT_MET, PENDING or UNREADABLE, and approval_source
# says what decided it. approval_blocker is the blocker id the merge round
# reports for anything but MET, decided here so that no agent maps a source
# to a blocker itself (#1517, #1518); it is empty when the status is MET.
#   review-decision  GitHub's reviewDecision: APPROVED is MET;
#                    CHANGES_REQUESTED and REVIEW_REQUIRED are NOT_MET.
#   required-count   reviewDecision is empty and the required approval count
#                    is known: 0 is MET, more than 0 is NOT_MET. A count of 0
#                    is known only when no review rule applies (see below).
#   merge-state      reviewDecision is empty, the count cannot be read, and
#                    GitHub's own mergeStateStatus is CLEAN, HAS_HOOKS or
#                    UNSTABLE, so no required review blocks the merge: MET.
#                    required_approvals stays empty: the count was not read,
#                    and approval_source says what decided the status instead.
#   other-blockers   reviewDecision is empty, the count cannot be read, and
#                    mergeStateStatus is BLOCKED, DIRTY or BEHIND while another
#                    blocker an agent can clear is present: a check in the
#                    rollup that has not passed (or no checks at all), a
#                    conflict (mergeable CONFLICTING, or DIRTY), a branch
#                    BEHIND its base, or an unresolved review thread, outdated
#                    or not (a rule can require conversations to be resolved,
#                    and an agent answers and resolves threads). GitHub folds
#                    every rule into that one state, so whether a review is
#                    also missing cannot be read until those clear: PENDING.
#                    The merge round clears the other blockers first and
#                    reads the approval again; it does not route PENDING to a
#                    person.
#                    An unreadable thread count is not a thread, so it alone
#                    never makes PENDING.
#   review-rule      reviewDecision is empty, the count cannot be read, the
#                    merge state is BLOCKED, no blocker an agent can clear is
#                    outstanding, and one of the two reads NAMED a review rule
#                    at a count of 0 (a code-owner, last-push or listed-
#                    reviewer rule, recorded in CLASSIC_RULE or RULES_RULE):
#                    NOT_MET. Everything else that can block has been excluded
#                    and a rule that only a person satisfies is known to
#                    apply, so the missing review is the blocker and the round
#                    says so by name rather than calling it unreadable.
#                    Confined to BLOCKED: CLEAN, HAS_HOOKS and UNSTABLE still
#                    win, and an agent-clearable blocker still gives PENDING.
#   facts-unreadable this tool could not take the measurement: a PR, review
#                    decision or rollup read failed, or mergeStateStatus is
#                    UNKNOWN (GitHub has not computed it) while the count cannot
#                    be read either.
#                    UNREADABLE. A failed measurement is not a finding about
#                    the pull request, so the merge round re-reads it on the
#                    next round instead of routing it to a person.
#   unreadable       none of the above: UNREADABLE. reviewDecision was outside
#                    the allow-list, or the state is BLOCKED with every check
#                    passed, no conflict, the branch up to date, no unresolved
#                    review thread and NO rule named by either read leaves
#                    only the rules a person satisfies, a required review
#                    among them, without this tool being able to name which.
#                    A draft pull request lands here too: DRAFT is a readable
#                    state that says nothing about reviews.
# A check has passed when its conclusion (a check run) or state (a status
# context) is SUCCESS, NEUTRAL or SKIPPED; anything else, an unfinished run
# included, has not.
# An empty reviewDecision does not mean that no review is required. GitHub
# publishes a decision only when a rule on the base branch requires at least
# one approving review. At a required count of 0 the field stays empty even
# while a code-owner, last-push or required-reviewer rule keeps the merge
# blocked (Mergify, "GitHub Rulesets Compatibility",
# https://docs.mergify.com/merge-queue/github-rulesets/). A count of 0 that
# comes with such a rule is therefore unknown, not 0, and the merge state
# decides: BLOCKED gives NOT_MET through review-rule, never MET.
#
# required_approvals is the highest of two counts:
#   classic   required_approving_review_count from
#             branches/<base>/protection/required_pull_request_reviews, or 0
#             when branches/<base> reports "protected": false. Unknown when
#             the count is 0 and require_code_owner_reviews or
#             require_last_push_approval is true.
#   rulesets  the highest required_approving_review_count among the
#             pull_request rules in rules/branches/<base> (read access is
#             enough), or 0 when no such rule applies. Unknown when that
#             highest count is 0 and a pull_request rule sets
#             require_code_owner_review or require_last_push_approval, or
#             lists required_reviewers.
# A count above 0 is kept whatever else the rule requires: GitHub publishes a
# decision for it, and an empty decision beside it is NOT_MET.
# A failed classic read, a 404 included, leaves the classic count unknown.
# The response text is not parsed. GitHub answers 404 when the branch has no
# review rule, and also when the token has no admin rights on the repository.
# The protection endpoint can return 404 while the branch reports
# "protected": true. Reading that 404 as zero would pass repositories that
# do require approvals. When only one count can be read and it is above zero,
# it is reported as a lower bound and the status is NOT_MET.

set -uo pipefail
export GIT_PAGER=cat GH_PAGER=cat PAGER=cat LESS=FRX
umask 077
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=autodrive_goal_lib.sh
. "$HERE/autodrive_goal_lib.sh"
# shellcheck source=workflow_gh_retry.sh
. "$HERE/workflow_gh_retry.sh"
# shellcheck source=workflow_github_repo.sh
. "$HERE/workflow_github_repo.sh"

state_dir="${AMPLIHACK_AUTODRIVE_STATE_DIR:-${AUTODRIVE_STATE_DIR:-}}"
scratch="${TMPDIR:-/tmp}"; cache=""; repo='{owner}/{repo}'
if goal_private_dir_ok "$state_dir"; then scratch="$state_dir"; else state_dir=""; fi
GH_READ_DIR="$(mktemp -d "$scratch/autodrive-platform.XXXXXX")" || GH_READ_DIR=""
# The sourced REST reader uses these settings.
# shellcheck disable=SC2034
GH_READ_ONCE=true GH_GOAL_PID="" GH_REST_HOST=""
if [ -n "$GH_READ_DIR" ]; then
  trap 'gh_goal_cancel; rm -rf -- "$GH_READ_DIR"' EXIT
  trap 'exit 129' HUP; trap 'exit 130' INT; trap 'exit 143' TERM
  if [ -n "$state_dir" ] && gh_rest_repo_context; then
    repo="$GH_REST_REPO"
    cache="$(goal_ci_cache_dir "$state_dir")" || cache=""
  fi
fi

digits() { case "${1:-}" in '' | *[!0-9]*) return 1 ;; esac; }
oneof() { # oneof <value> <default> <allowed>...: the value if allowed, else the default
  local v="$1" d="$2" a
  shift 2
  for a in "$@"; do [ "$v" = "$a" ] && { printf '%s' "$v"; return 0; }; done
  printf '%s' "$d"
}

PR="${1:-}"
case "$PR" in '' | *[!0-9]*) PR="$(gh pr view --json number --jq .number 2>/dev/null || printf '')" ;; esac
digits "$PR" || PR=""

# Use the latest check runs and the current status of each context at the
# sampled head. CHECKS is advisory for approvals. autodrive_expected_checks.sh measures CI readiness.
read_rollup() {
  local commit="repos/$repo/commits/$1" rows="$GH_READ_DIR/platform-checks.jsonl"
  gh_rest_pages "$commit/check-runs" "$cache" '
    (.check_runs | type == "array") and all(.check_runs[];
      (.conclusion | . == null or type == "string"))
  ' '.check_runs[] | (.conclusion // "")' > "$rows" || return $?
  gh_rest_pages "$commit/status" "$cache" '
    (.statuses | type == "array") and all(.statuses[]; (.state | type == "string"))
  ' '.statuses[].state' >> "$rows" || return $?
  jq -rs '
    if length == 0 then "none"
    elif all(.[]; ascii_upcase | . == "SUCCESS" or . == "NEUTRAL" or . == "SKIPPED") then "pass"
    else "not-passed" end
  ' "$rows"
}

VIEW_OK="false"
STATE=""; DRAFT=""; MERGEABLE=""; MSTATE=""; DECISION=""; HEAD=""; CHECKS=""; BASE=""
# REST lacks GitHub's rule-aware reviewDecision, so keep that field live.
if [ -n "$PR" ] && [ -n "$GH_READ_DIR" ] &&
  gh_rest_get "repos/$repo/pulls/$PR" "$cache" \
    "type == \"object\" and .number == (\"$PR\" | tonumber) and (.state | type == \"string\")" &&
  LINE="$(jq -r '
    [ (if .merged == true then "MERGED" else (.state | ascii_upcase) end),
      (.draft | tostring),
      (if .mergeable == true then "MERGEABLE" elif .mergeable == false then "CONFLICTING" else "UNKNOWN" end),
      (.mergeable_state // "unknown" | ascii_upcase), (.head.sha // ""), (.base.ref // "") ] | join("|")
  ' "$GH_READ_BODY" 2>/dev/null)"; then
  IFS='|' read -r pr_state pr_draft pr_mergeable pr_mstate pr_head pr_base <<<"$LINE"
  if [ -n "$pr_state" ] && goal_is_sha "$pr_head" &&
    rollup="$(read_rollup "$pr_head")" &&
    decision="$(gh pr view "$PR" --json reviewDecision --jq '.reviewDecision // ""' 2>/dev/null)"; then
    STATE="$pr_state"; DRAFT="$pr_draft"; MERGEABLE="$pr_mergeable"; MSTATE="$pr_mstate"
    HEAD="$pr_head"; BASE="$pr_base"; CHECKS="$rollup"; DECISION="$decision"; VIEW_OK=true
  fi
fi
CHECKS="$(oneof "$CHECKS" unreadable pass not-passed none)"
STATE="$(oneof "$STATE" UNKNOWN OPEN CLOSED MERGED)"
DRAFT="$(oneof "$DRAFT" unknown true false)"
MERGEABLE="$(oneof "$MERGEABLE" UNKNOWN MERGEABLE CONFLICTING)"
MSTATE="$(oneof "$MSTATE" UNKNOWN BEHIND BLOCKED CLEAN DIRTY DRAFT HAS_HOOKS UNSTABLE)"
case "$DECISION" in '' | APPROVED | CHANGES_REQUESTED | REVIEW_REQUIRED) ;; *) DECISION="UNKNOWN" ;; esac
case "$BASE" in '' | -* | /* | *..* | *//* | */ | *[!A-Za-z0-9._/-]*) BASE="" ;; esac

# Review threads. PAGINATED: `first:100` alone truncates, so a PR whose only
# unresolved thread is on page two would report 0. Per-page counts are summed;
# a page that is not a number or a failed later request makes the whole count
# unreadable. gh may print successful pages before returning a failure.
# OUTDATED THREADS COUNT. A thread goes outdated when the lines it was left on
# change; that does not answer it. GitHub's conversation-resolution rule
# requires every conversation resolved, outdated ones included, so a count
# that skipped them would call BLOCKED with only an outdated thread left
# UNREADABLE (a person's job) when an agent can resolve it, and would let the
# merge gate pass a merge GitHub then refuses.
PAGES="$(gh api graphql --paginate -F pr="${PR:-0}" -F owner='{owner}' -F name='{repo}' -f query='
  query($owner:String!,$name:String!,$pr:Int!,$endCursor:String){repository(owner:$owner,name:$name){
    pullRequest(number:$pr){reviewThreads(first:100,after:$endCursor){
      pageInfo{hasNextPage endCursor}
      nodes{isResolved}}}}}' \
  --jq '[.data.repository.pullRequest.reviewThreads.nodes[]|select(.isResolved==false)]|length' 2>/dev/null)" || PAGES=""
THREADS="$(printf '%s\n' "$PAGES" | awk 'NF==0{next} /^[0-9]+$/{s+=$1;n++;next} {bad=1} END{if(bad||!n) exit 1; print s}')" || THREADS=""
[ -n "$THREADS" ] || THREADS="unreadable"

# Required approvals: classic protection, then rulesets (see the header).
# A count of 0 made unknown by a code-owner, last-push or required-reviewer
# rule is left empty and named in *_RULE; it is never recorded as 0.
CLASSIC=""; RULES=""; CLASSIC_RULE=""; RULES_RULE=""
if [ -n "$BASE" ]; then
  base_path="$(jq -nr --arg base "$BASE" '$base | @uri')"
  V=""
  if gh_rest_get "repos/$repo/branches/$base_path/protection/required_pull_request_reviews" "$cache" 'type == "object"'; then
    V="$(jq -r '
      if ((.required_approving_review_count // 0) == 0) and (.require_code_owner_reviews == true or .require_last_push_approval == true)
      then "REVIEW_RULE" else (.required_approving_review_count // 0) end
    ' "$GH_READ_BODY" 2>/dev/null)" || V=""
  fi
  if [ "$V" = "REVIEW_RULE" ]; then
    CLASSIC_RULE="code-owner-or-last-push"
  elif digits "$V"; then
    CLASSIC="$V"
  else
    if gh_rest_get "repos/$repo/branches/$base_path" "$cache" '(.protected | type) == "boolean"' &&
      jq -e '.protected == false' "$GH_READ_BODY" >/dev/null; then CLASSIC=0; fi
  fi
  # Use the highest count and any named review rule across all pages.
  if gh_rest_pages "repos/$repo/rules/branches/$base_path" "$cache" 'type == "array"' \
      '.[] | select(.type == "pull_request") | (.parameters // {})' > "$GH_READ_DIR/platform-rules.jsonl" &&
    V="$(jq -rs '
      ([.[] | .required_approving_review_count // 0] | max // 0) as $count
      | [$count, any(.[]; .require_code_owner_review == true or .require_last_push_approval == true
                     or ((.required_reviewers // []) | length) > 0)] | @tsv
    ' "$GH_READ_DIR/platform-rules.jsonl" 2>/dev/null)" &&
    IFS=$'\t' read -r N NAMED_RULE <<<"$V" && digits "$N"; then
    if [ "$N" = "0" ] && [ "$NAMED_RULE" = true ]; then
      RULES_RULE="code-owner-last-push-or-reviewers"
    else
      RULES="$N"
    fi
  fi
fi
REQ=""
if [ -n "$CLASSIC" ] && [ -n "$RULES" ]; then
  REQ="$CLASSIC"; [ "$RULES" -gt "$REQ" ] && REQ="$RULES"
elif [ -n "$CLASSIC" ] && [ "$CLASSIC" -gt 0 ]; then
  REQ="$CLASSIC"
elif [ -n "$RULES" ] && [ "$RULES" -gt 0 ]; then
  REQ="$RULES"
fi

APPROVAL="UNREADABLE"; SOURCE="unreadable"
if [ "$VIEW_OK" != "true" ]; then
  # The one read every other field hangs off failed: a failed measurement,
  # not a finding about the pull request (see facts-unreadable above).
  SOURCE="facts-unreadable"
else
  case "$DECISION" in
    APPROVED) APPROVAL="MET"; SOURCE="review-decision" ;;
    CHANGES_REQUESTED | REVIEW_REQUIRED) APPROVAL="NOT_MET"; SOURCE="review-decision" ;;
    UNKNOWN)
      # A token outside the allow-list (#2259): the read succeeded and this
      # tool cannot interpret it, so a later read would not help. It goes to a
      # person, whatever the merge state or a readable count might say.
      SOURCE="unreadable" ;;
    '')
      if [ -n "$REQ" ]; then
        SOURCE="required-count"
        if [ "$REQ" = "0" ]; then APPROVAL="MET"; else APPROVAL="NOT_MET"; fi
      else
        # Another blocker an agent can clear (see other-blockers above).
        OTHER="false"
        [ "$CHECKS" = "pass" ] || OTHER="true"
        [ "$MERGEABLE" = "CONFLICTING" ] && OTHER="true"
        case "$THREADS" in 0 | unreadable) ;; *) OTHER="true" ;; esac
        case "$MSTATE" in
          CLEAN | HAS_HOOKS | UNSTABLE) APPROVAL="MET"; SOURCE="merge-state" ;;
          DIRTY | BEHIND) APPROVAL="PENDING"; SOURCE="other-blockers" ;;
          BLOCKED)
            if [ "$OTHER" = "true" ]; then
              APPROVAL="PENDING"; SOURCE="other-blockers"
            # A review rule only a person satisfies, named by either read at
            # a count of 0 (see review-rule above).
            elif [ -n "$CLASSIC_RULE" ] || [ -n "$RULES_RULE" ]; then
              APPROVAL="NOT_MET"; SOURCE="review-rule"
            fi ;;
          UNKNOWN)
            # GitHub has not computed the state and the count is unreadable:
            # nothing was measured, so nobody is woken for it.
            SOURCE="facts-unreadable" ;;
        esac
      fi
      ;;
  esac
fi
# The blocker id for the round, one per source (see the header). Decided
# here, never by the assessment agent.
BLOCKER=""
case "$APPROVAL" in
  MET) ;;
  PENDING) BLOCKER="approval-pending-other-blockers" ;;
  *) case "${SOURCE}:${DECISION}" in
       facts-unreadable:*) BLOCKER="approval-facts-unreadable" ;;
       unreadable:*) BLOCKER="approval-state-unreadable" ;;
       review-decision:CHANGES_REQUESTED) BLOCKER="changes-requested" ;;
       *) BLOCKER="required-approval-missing" ;;
     esac ;;
esac
SHOWN_C="${CLASSIC:-unreadable}"; [ -z "$CLASSIC_RULE" ] || SHOWN_C="unknown(${CLASSIC_RULE})"
SHOWN_R="${RULES:-unreadable}"; [ -z "$RULES_RULE" ] || SHOWN_R="unknown(${RULES_RULE})"
echo "INFO: approval: status=${APPROVAL} source=${SOURCE} blocker=${BLOCKER:-none} required=${REQ:-unknown} classic=${SHOWN_C}" \
  "rulesets=${SHOWN_R} review_decision=${DECISION:-<empty>} merge_state=${MSTATE} mergeable=${MERGEABLE} checks=${CHECKS} threads=${THREADS}" >&2

printf '{"pr":"%s","state":"%s","is_draft":"%s","mergeable":"%s","merge_state":"%s","review_decision":"%s","head_sha":"%s","base_ref":"%s","unresolved_threads":"%s","required_approvals":"%s","approval_blocker":"%s","approval_status":"%s","approval_source":"%s"}\n' \
  "$PR" "$STATE" "$DRAFT" "$MERGEABLE" "$MSTATE" "$DECISION" "$HEAD" "$BASE" "$THREADS" "$REQ" "$BLOCKER" "$APPROVAL" "$SOURCE"
