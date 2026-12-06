#!/usr/bin/env bash
# Post step-03's verdict for the head in the selected reviewer object.
set -uo pipefail
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GH_DEBUG GH_FORCE_TTY
umask 077

head_sha=
finish() {
  printf '{"verdict_posted":"%s","head_sha":"%s"}\n' "$1" "$head_sha"
  exit 0
}
fail() {
  printf 'WARNING: Crusty verdict post: %s\n' "$1" >&2
  finish false
}

helper="${AMPLIHACK_BIN:-amplihack}"
review="$(printf '%s' "${RECIPE_VAR_crusty_review:-}" \
  | "$helper" orch helper extract-json --require-field crusty_verdict 2>/dev/null)" \
  || fail 'could not extract the structured review'

# Check the JSON string first because command substitution strips trailing LF.
if ! jq -e '.reviewed_head_sha | strings |
  (length == 40 or length == 64) and (test("[^0123456789abcdef]") | not)' \
  >/dev/null 2>&1 <<< "$review"; then
  fail 'the selected review has no valid reviewed head'
fi
reviewed_head="$("$helper" orch helper extract-field --field reviewed_head_sha 2>/dev/null <<< "$review")" \
  || fail 'could not extract the reviewed head'
head_sha="$reviewed_head"

tools_dir="$(dirname -- "${BASH_SOURCE[0]}")"
# shellcheck source=recipe_var.sh
. "$tools_dir/recipe_var.sh" 2>/dev/null || fail 'recipe variable reader is unavailable'
word=BLOCKING
# Compare with the original JSON string because rv_field strips trailing LF.
if candidate="$(rv_field crusty_verdict crusty_verdict 2>/dev/null)" &&
   [[ "$candidate" == CLEAN || "$candidate" == MINOR_ONLY ]] &&
   jq -es --arg word "$candidate" 'length == 1 and .[0].crusty_verdict == $word' \
     >/dev/null 2>&1 <<< "${RECIPE_VAR_crusty_verdict:-}"; then
  word="$candidate"
fi
first_line="Crusty verdict: $word at $head_sha"
pr="$(jq -ers 'select(length == 1) | .[0].pr |
  select(type == "number" or type == "string") | tostring |
  select(test("\\A[1-9][0-9]*\\z"))' 2>/dev/null <<< "${RECIPE_VAR_crusty_round_context:-}")" \
  || fail 'the round context has no valid pull request number'

# shellcheck source=workflow_github_repo.sh
. "$tools_dir/workflow_github_repo.sh" 2>/dev/null || fail 'repository resolver is unavailable'
# shellcheck source=workflow_gh_retry.sh
. "$tools_dir/workflow_gh_retry.sh" 2>/dev/null || fail 'GitHub error classifier is unavailable'
repo="$(parse_github_repo_identity "$(git config --get remote.origin.url 2>/dev/null)")" \
  || fail 'could not resolve the worktree repository'
endpoint="repos/$repo/issues/$pr/comments"

scratch="$(mktemp -d "${TMPDIR:-/tmp}/crusty-verdict.XXXXXX" 2>/dev/null)" \
  || fail 'could not create private temporary storage'
trap 'rm -rf -- "$scratch" 2>/dev/null || printf "%s\n" "WARNING: Crusty verdict post: temporary storage cleanup failed" >&2' EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM
body="$(mktemp "$scratch/body.XXXXXX" 2>/dev/null)" || fail 'could not create the comment body file'
# Both write paths use the same body. Screen the ID and summary independently
# so a safe ID still identifies a withheld summary.
if ! jq -jr --arg first "$first_line" --arg pr "$pr" \
  --arg round_label "${RECIPE_VAR_autodrive_round_label:-}" '
  def one_line: gsub("\r\n|[\r\n]"; " ");
  def contains_env($env_values):
    . as $text | any($env_values[]; . as $value | $text | contains($value));
  def sensitive($env_values):
    test([
      "/(?:home|Users)/|/root(?:/|\\b)|~[A-Za-z0-9_.-]*/|[A-Za-z]:[/\\\\]Users[/\\\\]",
      "gh[pousr]_[A-Za-z0-9]{16,}|github_pat_[A-Za-z0-9_]{16,}|(?:AKIA|ASIA)[0-9A-Z]{16}",
      "\\b(?:sk-[A-Za-z0-9_-]{20,}|xox[baprs]-[A-Za-z0-9-]{10,}|eyJ[A-Za-z0-9_-]+\\.[A-Za-z0-9_-]+\\.[A-Za-z0-9_-]+)",
      "-----BEGIN [A-Z ]*PRIVATE KEY-----|https?://[^/@[:space:]]+@",
      "\\b(?:[A-Z0-9]+_)*(?:authorization|bearer|password|token|secret|api[ _-]?key|credential)(?:_[A-Z0-9]+)*\\s*(?::|=(?!=))",
      "\\b(?:bearer|gh auth|logged in to|authentication output)\\s+",
      "\\b(?:active account|git operations protocol|token scopes)\\s*:"
    ] | join("|"); "i") or
    contains_env($env_values);
  def withheld: ("withheld\n" | stderr | empty), .;
  # Exempt only recognized public values for these keys. A credential variable
  # with the same value still contributes to the substring check.
  def public_runtime_setting:
    ((.key | IN("RECIPE_VAR_autodrive_dry_run", "AUTODRIVE_DRY_RUN",
                "RECIPE_VAR_no_merge", "NO_MERGE", "AUTODRIVE_GUIDANCE_UNKNOWN")) and
     (.value | IN("true", "false"))) or
    ((.key | IN("AUTODRIVE_GOAL_CONTRACT", "AMPLIHACK_NONINTERACTIVE",
                "AMPLIHACK_RUST_RUNTIME")) and .value == "1") or
    (.key == "AMPLIHACK_SKIP_AUTO_INSTALL" and (.value | IN("1", "true"))) or
    (.key == "AMPLIHACK_WORK_ROOT_EXPLICIT" and (.value | IN("0", "1"))) or
    ((.key | IN("AMPLIHACK_DEPTH", "AMPLIHACK_SESSION_DEPTH", "AMPLIHACK_MAX_DEPTH")) and
     (.value | test("\\A[0-9]+\\z"))) or
    (.key == "GIT_TERMINAL_PROMPT" and .value == "0") or
    ((.key | IN("GIT_PAGER", "GH_PAGER", "PAGER")) and .value == "cat") or
    (.key == "LESS" and .value == "FRX");
  # Ignore the flattened metadata keys without using their values. The same
  # values can still match independently in credential variables.
  def public_verdict_metadata:
    (.key | split("__")) as $parts |
    (($parts | length) == 2) and ($parts[0] == "RECIPE_VAR_crusty_verdict") and
    ($parts[1] | IN("crusty_verdict", "verdict_source", "concern_count"));
  # Match the PR selected above and the label formats used by the launcher.
  # Compare flattened aliases with current context because they can be stale.
  def public_round_metadata:
    (.key | split("__")) as $parts |
    ((.value == $pr) and
      ((.key | IN("RECIPE_VAR_pr_number", "PR_NUMBER")) or
       $parts == ["RECIPE_VAR_crusty_round_context", "pr"])) or
    ((.value == $round_label) and
      ($round_label | test("\\A(?:round|turn-[0-9]{1,9}|review-[0-9]{8}T[0-9]{6}Z)\\z")) and
      ((.key | IN("RECIPE_VAR_autodrive_round_label", "AUTODRIVE_ROUND_LABEL")) or
       $parts == ["RECIPE_VAR_crusty_round_context", "round_label"]));
  [env | del(.RECIPE_VAR_crusty_review, .SHLVL) | to_entries[] |
    select((public_runtime_setting or public_verdict_metadata or public_round_metadata) | not) |
    .value | one_line | select(length > 0)] as $env_values |
  (if .concerns == null then [] else .concerns end) as $concerns |
  if ($concerns | type) != "array" or
     (all($concerns[]; type == "object" and (.id | type == "string" and length > 0) and
       (.summary | type == "string" and length > 0)) | not)
  then error("malformed concerns")
  else $first + "\n\n", ($concerns[] |
    (.id | one_line | if (test("\\S") and (sensitive($env_values) | not))
      then . else "[Concern ID withheld]" | withheld end) as $id |
    (.summary | one_line | if
      sensitive($env_values) or
      ($id != "[Concern ID withheld]" and (($id + ": " + .) | contains_env($env_values))) or
      (test("\\S") | not)
      then "[Concern details withheld]" | withheld
      elif startswith("Crusty verdict:") then "> " + . else . end) as $summary |
    # Four spaces after the blank line keep every concern literal in GFM.
    "    " + $id + ": " + $summary + "\n")
  end
' 2>"$scratch/render-diagnostic" <<< "$review" > "$body"; then
  fail 'could not render the comment from the review concerns'
fi
if [ -s "$scratch/render-diagnostic" ]; then
  printf '%s\n' 'WARNING: Crusty verdict post: one or more concern IDs or summaries were withheld.' >&2
fi

export LC_ALL=C GH_PAGER=cat GH_PROMPT_DISABLED=1
export GH_HOST=github.com GH_REPO="github.com/$repo"
# Check 79 before handling any other status. Never expose raw gh output.
gh_status() {
  if [ "$1" -eq 79 ]; then
    printf '%s\n' 'ERROR: Crusty verdict post: GitHub command returned terminal status 79' >&2
    exit 79
  fi
}
status=0
gh api user </dev/null > "$scratch/user" 2> "$scratch/error" || status=$?
gh_status "$status"
[ "$status" -eq 0 ] || fail "could not read the posting identity (exit $status)"
login="$(jq -ers 'select(length == 1) | .[0].login | strings |
  select(test("\\A[A-Za-z0-9-]+(?:\\[bot\\])?\\z"))' "$scratch/user" 2>/dev/null)" \
  || fail 'GitHub returned no usable posting identity'

gh api "$endpoint" --paginate </dev/null > "$scratch/comments" 2> "$scratch/error" || status=$?
gh_status "$status"
[ "$status" -eq 0 ] || fail "could not read pull request comments (exit $status)"
duplicate="$(jq -rs --arg login "$login" --arg first "$first_line" '
  def comment: type == "object" and (.body | type) == "string" and
    has("user") and (.user == null or (.user.login | type == "string" and length > 0));
  if length == 0 or (all(.[]; type == "array" and all(.[]; comment)) | not)
  then error("unusable comment pages")
  else any(.[][]; .user.login == $login and (.body | split("\n")[0]) == $first)
  end
' "$scratch/comments" 2>/dev/null)" || fail 'GitHub returned unusable pull request comments'
[ "$duplicate" != true ] || finish true

# The CLI prints a URL. REST returns a JSON issue comment with an html_url.
# Both receipts must identify a specific comment on the selected PR.
confirm_receipt() {
  jq -eRs --arg format "$1" --arg repo "$repo" --arg pr "$pr" '
    (if $format == "json" then fromjson | .html_url else rtrimstr("\n") end) |
    strings | capture("\\Ahttps://github\\.com/(?<repo>[A-Za-z0-9_-]+/[A-Za-z0-9._-]+)/(pull|issues)/(?<pr>[1-9][0-9]*)#issuecomment-[1-9][0-9]*\\z") |
    ((.repo | ascii_downcase) == ($repo | ascii_downcase) and .pr == $pr)
  ' "$scratch/result" >/dev/null 2>&1
}

gh pr comment "$pr" --body-file - < "$body" > "$scratch/result" 2> "$scratch/error" || status=$?
gh_status "$status"
if [ "$status" -eq 0 ]; then
  confirm_receipt url || fail 'GitHub returned no valid comment receipt'
  finish true
fi

# A definitive GraphQL rejection is the only case where REST can safely write.
# Any stdout or mixed diagnostic leaves the result of the first write uncertain.
diagnostic="$(< "$scratch/error")"
error_class="$(classify_gh_error "$scratch/error" explicit)"
rejection='^GraphQL: (forbidden|not authorized|unauthorized|permission denied|access denied|not permitted|resource not accessible|could not resolve|rejected|refused)([^[:alnum:]]|$)'
rate_rejection='^GraphQL: (API rate limit (already )?exceeded|you have exceeded a secondary rate limit|was submitted too quickly)([^[:alnum:]]|$)'
shopt -s nocasematch
if [[ -s "$scratch/result" || "$diagnostic" != 'GraphQL: '* || "$diagnostic" == *$'\n'* ]] ||
   ! { [[ "$error_class" == rate_limit && "$diagnostic" =~ $rate_rejection ]] ||
       [[ "$error_class" != transient && "$diagnostic" =~ $rejection ]]; }; then
  fail "GitHub did not confirm the comment (exit $status, $error_class)"
fi
printf '%s\n' 'WARNING: Crusty verdict post: GraphQL rejected the comment. Trying REST once.' >&2

status=0
gh api "$endpoint" -F "body=@$body" </dev/null > "$scratch/result" 2> "$scratch/error" || status=$?
gh_status "$status"
[ "$status" -eq 0 ] || fail "REST did not confirm the comment (exit $status)"
confirm_receipt json || fail 'REST returned no valid comment receipt'
finish true
