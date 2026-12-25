# shellcheck shell=bash
# autodrive_followups_file.sh - the `file` command of autodrive_followups.sh
# (issue #1979), and the parent-task comment it posts. Sourced by
# autodrive_followups.sh after its arguments are parsed and its helpers are
# defined; never run on its own. It uses STATE, PR, TASK_ID, TASK_FILE, HERE,
# PRIV, TSV, SET_FILE, ERR_FILE, LABEL, LABEL_COLOUR, LABEL_DESC, ID_RE and
# JQ_MISSING, the helpers state_ok, safe_file, write_state, norm_set, rows_ok,
# filed_ids, parent_key, parent_commented, resolve_task, closing_ref, gh_line,
# priv_dir and fail from there, cell() and issue_title() from
# autodrive_finding_rules.sh, and autodrive_crusty_manifest_row from
# autodrive_state.sh.
#
# file  One `gh issue create --repo <owner/repo of the PR> --label follow-up`
#       per finding id with no row in followups.tsv, after one
#       `gh label create` for the label itself; the row (id, issue, task, PR)
#       is appended straight after each create. The title is issue_title() of
#       the finding summary: the finding in plain words, no task id, no
#       truncation marker. The body carries the task, the PR, the finding and
#       the last crusty round recorded. When the task is an issue (#N), one
#       `gh issue comment` on it then lists every follow-up, because merging
#       the PR closes that issue while the follow-ups stay open;
#       followups.parent records the list posted, and a changed list is posted
#       again. On failure: followups.error, exit 1 (gh's 79 is final and
#       passed through); a full run removes it.
#       With --minor-issues one_per_pr (#3564) the unfiled findings become
#       items of the PR's one grouped issue (group_issue below) instead, and
#       each gets a row with that issue's number.
# group The grouped issue on its own, for the goal loop's agent (cmd_group).

# crusty_round: the label of the last loop-written crusty round, or nothing
# when no manifest row names a readable record. The follow-up set spans
# rounds, so this is the round standing at filing time, not one per finding.
# The record is not hashed again: collect already bound it to the manifest,
# and a round that cannot be read must not end the drive.
crusty_round() {
  local row file
  row="$(autodrive_crusty_manifest_row "$STATE")" || return 0
  file="${row%% *}"
  [ -n "$file" ] && [ ! -L "$STATE/$file" ] && [ -f "$STATE/$file" ] || return 0
  LC_ALL=C sed -n '1s/.*"round_label"[[:space:]]*:[[:space:]]*"\([A-Za-z0-9._-]\{1,64\}\)".*/\1/p' \
    -- "$STATE/$file" 2>/dev/null
}

# task_text <task>: the task id as a body shows it. An issue reference stays a
# link; any other text is made inert by cell().
task_text() {
  if [[ "$1" =~ ^#[1-9][0-9]*$ ]]; then printf '%s' "$1"; else cell "$1"; fi
}

# post_parent: one comment on the task issue listing every follow-up, posted
# again only when the list changed; followups.parent records the list posted.
post_parent() {
  local key num tf rc
  key="$(parent_key)"
  if [ -z "$key" ]; then
    [ ! -s "$TSV" ] || echo "INFO: followups: the task is not an issue number; no comment lists the follow-ups" >&2
    return 0
  fi
  parent_commented && return 0
  num="${key%%:*}"; tf="$PRIV/parent.md"
  { printf 'Auto-drive filed follow-up issues for the minor crusty findings on PR #%s.\n' "$PR"
    printf 'Merging that PR closes this issue. The task is not complete until these are done:\n\n'
    LC_ALL=C awk -F '\t' 'NF { printf "- #%s (finding `%s`)\n", $2, $1 }' "$TSV"
    printf '\n<!-- autodrive-followups-parent pr=%s -->\n' "$PR"
  } > "$tf" || fail followup-comment-failed "the comment body for #${num} could not be written"
  gh issue comment "$num" --repo "$repo" --body-file "$tf" < /dev/null > /dev/null 2>"$PRIV/gh.err"; rc=$?
  [ "$rc" -ne 79 ] || fail followup-comment-failed "gh issue comment on #${num} exited 79; that code is final and is not retried" 79
  [ "$rc" -eq 0 ] || fail followup-comment-failed "gh issue comment on #${num} exited ${rc}: $(gh_line "$PRIV/gh.err")"
  printf '%s\n' "$key" | write_state followups.parent \
    || fail followup-state-unsafe "the comment on #${num} was posted but followups.parent could not be written; a rerun posts it again"
  echo "INFO: followups: the follow-up list is posted on task #${num}" >&2
}

cmd_file() {
  local fset total filed n task="" shown="" prj url body repo out rc num re title id summary evidence created=0 tf
  local round="not recorded" lab mode=each unfiled
  [ -z "${JQ_MISSING:-}" ] || { echo "ERROR: followup-create-failed: jq is not on PATH" >&2; exit 1; }
  state_ok || { echo "ERROR: followup-state-unsafe: the state dir is not private to this user" >&2; exit 1; }
  for n in followups.jsonl followups.tsv followups.error followups.parent; do
    safe_file "$STATE/$n" || fail followup-state-unsafe "$n is a symlink, not a regular file, or not private"
  done
  fset="$(norm_set "$SET_FILE")" || fail followup-set-invalid "followups.jsonl has a line that is not a valid finding"
  total="$(printf '%s' "$fset" | jq length)"
  rows_ok || fail followup-row-malformed "followups.tsv has a row that is not id, issue, task, PR #${PR}"
  filed="$(filed_ids)"
  n="$(printf '%s' "$fset" | jq --argjson d "$filed" '[.[] | select(.id as $i | $d | index([$i]) | not)] | length')"
  if [ "$n" = 0 ] && parent_commented; then
    rm -f -- "$ERR_FILE"
    echo "INFO: followups: every minor finding has an issue (${total} in the set)" >&2
    printf 'followups-ok %s\n' "$total"
    exit 0
  fi
  [ "$n" = 0 ] || mode="$(minor_issues_mode)"
  if [ "$n" != 0 ] && [ -n "$TASK_ID" ]; then
    task="$(resolve_task "$TASK_ID")" || fail followup-task-unresolved "the plan task id is blank, or a number that is zero or over 10 digits"
  fi
  . "$HERE/workflow_issue_tracking.sh" 2>/dev/null && declare -F sanitize_cli_output >/dev/null \
    || fail followup-create-failed "workflow_issue_tracking.sh is missing beside autodrive_followups.sh"
  priv_dir || fail followup-create-failed "no private temporary directory"
  prj="$(gh pr view "$PR" --json url,body,title < /dev/null 2>"$PRIV/gh.err")"; rc=$?
  [ "$rc" -ne 79 ] || fail followup-repo-unresolved "gh exited 79 reading PR #${PR}; that code is final and is not retried" 79
  [ "$rc" -eq 0 ] || fail followup-repo-unresolved "gh pr view ${PR} exited ${rc}: $(gh_line "$PRIV/gh.err")"
  url="$(printf '%s' "$prj" | jq -r '.url // "" | strings' 2>/dev/null)"
  re="^https://github\\.com/([A-Za-z0-9_-]+/[A-Za-z0-9._-]+)/pull/${PR}\$"
  [[ "$url" =~ $re ]] || fail followup-repo-unresolved "the URL of PR #${PR} is not https://github.com/<owner>/<repo>/pull/${PR}"
  repo="${BASH_REMATCH[1]}"
  PR_TITLE="$(printf '%s' "$prj" | jq -r '.title // "" | strings' 2>/dev/null)"
  if [ "$n" != 0 ]; then
    if [ -z "$task" ]; then
      body="$(printf '%s' "$prj" | jq -r '.body // "" | strings' 2>/dev/null)"
      num="$(printf '%s' "$body" | closing_ref)"
      if [ -z "$num" ] && [ -n "$TASK_FILE" ] && [ -f "$TASK_FILE" ]; then num="$(closing_ref < "$TASK_FILE")"; fi
      [ -n "$num" ] && task="$(resolve_task "$num")" \
        || fail followup-task-unresolved "no plan task id, and neither the PR body nor the task names Closes/Fixes/Resolves #N"
    fi
    echo "INFO: followups: filing ${n} follow-up(s) in ${repo} for task ${task}, PR #${PR} (${mode})" >&2
    # The label, once per run and before the first issue (#2915). Advisory: a
    # refusal is logged with gh's own message and the drive goes on, because
    # every create below carries --label and reports a refusal of its own.
    if gh label create "$LABEL" --repo "$repo" --force --color "$LABEL_COLOUR" \
         --description "$LABEL_DESC" < /dev/null > /dev/null 2>"$PRIV/gh.err"
    then echo "INFO: followups: the ${LABEL} label is present in ${repo}" >&2
    else echo "INFO: followups: gh label create ${LABEL} in ${repo} did not succeed: $(gh_line "$PRIV/gh.err"); the creates carry --label and report any refusal" >&2
    fi
    lab="$(crusty_round)"; [ -z "$lab" ] || round="$lab"
  fi
  if [ "$mode" = one_per_pr ]; then
    unfiled="$(printf '%s' "$fset" | jq -c --argjson d "$filed" '[.[] | select(.id as $i | $d | index([$i]) | not)]')"
    REASON_DEFAULT="Filed from the follow-up set of the crusty loop, which fixes no minor finding in the pull request."
    group_issue "$repo" "$task" "$unfiled"
    while read -r id; do
      [[ "$id" =~ $ID_RE ]] || fail followup-set-invalid "a finding id is not valid"
      { safe_file "$TSV" && printf '%s\t%s\t%s\t%s\n' "$id" "$GROUP_NUM" "$task" "$PR" >> "$TSV"; } \
        || fail followup-state-unsafe "#${GROUP_NUM} lists ${id} but its followups.tsv row could not be written; a rerun adds nothing to it"
      created=$((created + 1))
      echo "INFO: followup ${id} -> #${GROUP_NUM} (task ${task}, PR #${PR})" >&2
    done < <(printf '%s' "$unfiled" | jq -r '.[].id')
  fi
  [ -z "$task" ] || shown="$(task_text "$task")" || fail followup-create-failed "the task id could not be made safe to show"
  tf="$PRIV/body.md"
  [ "$mode" = one_per_pr ] || while IFS=$'\x1f' read -r id summary evidence; do
    [[ "$id" =~ $ID_RE ]] || fail followup-set-invalid "a finding id is not valid"
    # The finding in plain words, with no task id: the fallback keeps a finding
    # whose summary is empty from reaching gh as an empty title (#2915).
    title="$(issue_title "$summary" "Minor crusty finding ${id}")"
    { printf 'Follow-up from the auto-drive crusty review of PR #%s.\n\n' "$PR"
      printf 'Task: %s\nFinding: %s (severity: minor)\nCrusty round: %s\n\n' "$shown" "$id" "$round"
      printf 'Summary: %s\nEvidence: %s\n\n' "$(cell "$summary")" "$(cell "$evidence")"
      printf '<!-- autodrive-followup task=%s finding=%s -->\n' "$shown" "$id"
    } > "$tf" || fail followup-create-failed "the issue body for ${id} could not be written"
    out="$(gh issue create --repo "$repo" --title "$title" --label "$LABEL" --body-file "$tf" < /dev/null 2>"$PRIV/gh.err")"; rc=$?
    [ "$rc" -ne 79 ] || fail followup-create-failed "gh issue create for ${id} exited 79; that code is final and is not retried" 79
    [ "$rc" -eq 0 ] || fail followup-create-failed "gh issue create for ${id} exited ${rc}: $(gh_line "$PRIV/gh.err")"
    out="${out%$'\n'}"; out="${out##*$'\n'}"
    re="^https://github\\.com/${repo//./\\.}/issues/([1-9][0-9]{0,9})\$"
    [[ "$out" =~ $re ]] || fail followup-create-failed "gh issue create for ${id} printed no issue URL of ${repo}"
    num="${BASH_REMATCH[1]}"
    { safe_file "$TSV" && printf '%s\t%s\t%s\t%s\n' "$id" "$num" "$task" "$PR" >> "$TSV"; } \
      || fail followup-state-unsafe "issue #${num} was created for ${id} but its followups.tsv row could not be written; a rerun files it again"
    created=$((created + 1))
    echo "INFO: followup ${id} -> #${num} (task ${task}, PR #${PR})" >&2
  done < <(printf '%s' "$fset" | jq -r --argjson d "$filed" \
             '.[] | select(.id as $i | $d | index([$i]) | not) | [.id, .summary, .evidence] | join("\u001f")')
  [ "$created" = "$n" ] || fail followup-create-failed "${created} of ${n} follow-up issue(s) were filed"
  post_parent
  rm -f -- "$ERR_FILE"
  printf 'followups-ok %s\n' "$total"
}

# --- the PR's one grouped follow-up issue (#3564) ------------------------------
# minor_issues_mode: each or one_per_pr, from MINOR_ISSUES. Empty or blank is
# each; an unknown value is reported on stderr, as the reading reports it, and
# each applies.
minor_issues_mode() {
  local v="$MINOR_ISSUES"
  v="${v#"${v%%[![:space:]]*}"}"; v="${v%"${v##*[![:space:]]}"}"
  case "$v" in
    ""|each) printf each ;;
    one_per_pr) printf one_per_pr ;;
    *) echo "ERROR: autodrive_minor_issues must be each or one_per_pr (got '$(printf '%s' "$v" | LC_ALL=C tr -cd '[:print:]' | head -c 80)'); each applies" >&2
       printf each ;;
  esac
}

# The marker line in the grouped issue's body; the issue is found again by
# it, never by its title. Each item contains `<!-- finding=<id> -->`.
group_marker() { printf '<!-- autodrive-minor-issue repo=%s pr=%s -->' "$1" "$PR"; }
GROUP_MAX=65000 # characters; GitHub's limit for an issue body is 65536
# A grouped item's id may carry its round name, `turn-<NNN>.`, before an id of
# up to 64 characters.
GROUP_ID_RE='^[A-Za-z0-9._-]{1,79}$'

# group_issue <repo> <task or empty> <findings JSON array>: sets GROUP_NUM to
# the PR's grouped follow-up issue. One paginated REST list of the repo's open
# follow-up issues finds it by its marker (the lowest number when several
# hold it; a closed one is not reused). Ids it lists, and repeats within the
# batch, are not added again. One create, or one PATCH of the whole body, or
# nothing when every id is listed. A new title ends with PR_TITLE, read once
# with gh pr view when it is unset.
group_issue() {
  local repo="$1" task="$2" set="$3" marker list rc found have items n body tf title out re
  marker="$(group_marker "$repo")"
  list="$(gh api --paginate "repos/${repo}/issues?labels=${LABEL}&state=open&per_page=100" < /dev/null 2>"$PRIV/gh.err")"; rc=$?
  [ "$rc" -ne 79 ] || fail followup-create-failed "gh api listing the open ${LABEL} issues of ${repo} exited 79; that code is final and is not retried" 79
  [ "$rc" -eq 0 ] || fail followup-create-failed "gh api listing the open ${LABEL} issues of ${repo} exited ${rc}: $(gh_line "$PRIV/gh.err")"
  found="$(printf '%s' "$list" | jq -cs --arg m "$marker" '
    [.[] | if type == "array" then .[] else . end
     | select(type == "object" and (has("pull_request") | not) and (.number | type) == "number")
     | select((.body // "") | split("\n") | any(.[]; sub("\r\\z"; "") == $m))]
    | sort_by(.number) | first // empty | {number, body: (.body // "")}' 2>/dev/null)" \
    || fail followup-create-failed "the list of open ${LABEL} issues of ${repo} could not be read"
  have='[]'
  [ -z "$found" ] || have="$(printf '%s' "$found" | jq -c '[.body | scan("<!-- finding=([A-Za-z0-9._-]{1,79}) -->") | .[0]]')"
  items=""; n=0
  while IFS=$'\x1f' read -r id summary evidence reason; do
    [[ "$id" =~ $GROUP_ID_RE ]] || fail followup-set-invalid "a finding id is not valid"
    [ -n "$summary" ] || summary="Minor finding ${id}"
    [ -n "$reason" ] || reason="$REASON_DEFAULT"
    items+="- [ ] $(cell "$summary") <!-- finding=${id} -->"$'\n'"  - Evidence: $(cell "$evidence")"$'\n'"  - Reason: $(cell "$reason")"$'\n'
    n=$((n + 1))
  done < <(printf '%s' "$set" | jq -r --argjson have "$have" '
    reduce .[] as $x ([]; if any(.[]; .id == $x.id) then . else . + [$x] end)
    | .[] | select(.id as $i | $have | index([$i]) | not)
    | [.id, .summary, .evidence, (.reason // "")] | join("\u001f")')
  if [ -n "$found" ]; then
    GROUP_NUM="$(printf '%s' "$found" | jq -r .number)"
    if [ "$n" = 0 ]; then
      echo "INFO: followups: every finding is already an item of #${GROUP_NUM} in ${repo}" >&2; return 0
    fi
    body="$(printf '%s' "$found" | jq -r .body)"
    body="${body%$'\n'}"$'\n'"${items}"
  else
    [ "$n" != 0 ] || return 0
    body="Minor review findings from pull request #${PR} that were not fixed in it: one item per finding, with its evidence and the reason it was not fixed."$'\n\n'"Pull request: #${PR}"$'\n'
    [ -z "$task" ] || body+="Task: $(task_text "$task")"$'\n'
    body+="${marker}"$'\n\n'"${items}"
  fi
  [ "${#body}" -le "$GROUP_MAX" ] \
    || fail followup-create-failed "the grouped issue body for PR #${PR} would be ${#body} characters, above ${GROUP_MAX}; file the remaining findings another way"
  tf="$PRIV/group.md"
  printf '%s' "$body" > "$tf" || fail followup-create-failed "the grouped issue body could not be written"
  if [ -n "$found" ]; then
    jq -n --rawfile b "$tf" '{body: $b}' > "$PRIV/patch.json" \
      || fail followup-create-failed "the update of #${GROUP_NUM} could not be written"
    gh api -X PATCH "repos/${repo}/issues/${GROUP_NUM}" --input "$PRIV/patch.json" < /dev/null > /dev/null 2>"$PRIV/gh.err"; rc=$?
    [ "$rc" -ne 79 ] || fail followup-create-failed "gh api updating #${GROUP_NUM} exited 79; that code is final and is not retried" 79
    [ "$rc" -eq 0 ] || fail followup-create-failed "gh api updating #${GROUP_NUM} exited ${rc}: $(gh_line "$PRIV/gh.err")"
    echo "INFO: followups: ${n} item(s) added to #${GROUP_NUM} in ${repo} (PR #${PR})" >&2
    return 0
  fi
  [ -n "${PR_TITLE+x}" ] || PR_TITLE="$(gh pr view "$PR" --repo "$repo" --json title --jq .title < /dev/null 2>/dev/null)" || PR_TITLE=""
  title="Minor review findings left from pull request #${PR}"
  out="$(issue_title "${PR_TITLE:-}" "")"; [ -z "$out" ] || title="${title}: ${out}"
  title="$(jq -rn --arg t "$title" '$t[0:256]')"
  out="$(gh issue create --repo "$repo" --title "$title" --label "$LABEL" --body-file "$tf" < /dev/null 2>"$PRIV/gh.err")"; rc=$?
  [ "$rc" -ne 79 ] || fail followup-create-failed "gh issue create for PR #${PR}'s grouped issue exited 79; that code is final and is not retried" 79
  [ "$rc" -eq 0 ] || fail followup-create-failed "gh issue create for PR #${PR}'s grouped issue exited ${rc}: $(gh_line "$PRIV/gh.err")"
  out="${out%$'\n'}"; out="${out##*$'\n'}"
  re="^https://github\\.com/${repo//./\\.}/issues/([1-9][0-9]{0,9})\$"
  [[ "$out" =~ $re ]] || fail followup-create-failed "gh issue create for PR #${PR}'s grouped issue printed no issue URL of ${repo}"
  GROUP_NUM="${BASH_REMATCH[1]}"
  echo "INFO: followups: #${GROUP_NUM} in ${repo} groups ${n} finding(s) of PR #${PR}" >&2
}

# group: the command. Prints the grouped issue's URL, or nothing when the
# findings file contains no finding. A bad line fails; it is never dropped.
cmd_group() {
  local set task=""
  [ -z "${JQ_MISSING:-}" ] || { echo "ERROR: followup-create-failed: jq is not on PATH" >&2; exit 1; }
  if [ -n "$TASK_ID" ]; then task="$(resolve_task "$TASK_ID")" || usage "--task-id must be #N or text; a number is 1 to 10 digits and not zero"; fi
  set="$(jq -sc "$AUTODRIVE_FINDING_JQ"'
    if all(.[]; type == "object" and (.id | type) == "string" and (.id | test("\\A[A-Za-z0-9._-]{1,79}\\z"))
                and all(.summary, .evidence, .reason; . == null or type == "string"))
    then map({id, summary: (.summary // "" | summary_text), evidence: (.evidence // "" | clean), reason: (.reason // "" | clean)})
    else error("bad finding line") end' < "$FINDINGS" 2>/dev/null)" \
    || fail followup-set-invalid "a line of --findings is not an object with an id (1 to 79 of A-Za-z0-9._-) and string summary, evidence and reason"
  if [ "$(printf '%s' "$set" | jq length)" = 0 ]; then
    echo "INFO: followups: --findings contains no finding; nothing to group" >&2; exit 0
  fi
  . "$HERE/workflow_issue_tracking.sh" 2>/dev/null && declare -F sanitize_cli_output >/dev/null \
    || fail followup-create-failed "workflow_issue_tracking.sh is missing beside autodrive_followups.sh"
  priv_dir || fail followup-create-failed "no private temporary directory"
  REASON_DEFAULT="No reason was given."
  group_issue "$REPO" "$task" "$set"
  printf 'https://github.com/%s/issues/%s\n' "$REPO" "$GROUP_NUM"
}
