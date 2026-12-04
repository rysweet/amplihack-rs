#!/usr/bin/env bash
# Behaviour coverage for a build that changes branch in its own worktree.
set -euo pipefail
umask 022
unset AMPLIHACK_HOME CODEX_HOME GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GH_REPO
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
TOOLS="$ROOT/amplifier-bundle/tools"
WORK="$(mktemp -d "${TMPDIR:?}/issue-3590.XXXXXX")"
cleanup() {
  local rc=$?
  if [ "$rc" -ne 0 ] && [ -n "${CASE:-}" ]; then
    cat "$CASE/err" "$CASE/agent-calls" >&2 2>/dev/null || :
    jq '{run:.goal.run,prs:.goal.prs}' "$CASE/state/turns/002/reading.json" >&2 2>/dev/null || :
  fi
  rm -rf -- "$WORK"
  exit "$rc"
}
trap cleanup EXIT
export HOME="$WORK/home" GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
export GIT_PAGER=cat GH_PAGER=cat PAGER=cat GIT_TERMINAL_PROMPT=0
mkdir -p "$HOME" "$WORK/bin"

cat > "$WORK/bin/gh" <<'GH'
#!/usr/bin/env bash
set -euo pipefail
printf '%s\n' "$*" >> "$CASE/gh-calls"
filter() {
  local f=""
  while [ "$#" -gt 0 ]; do
    case "$1" in --jq|-q) f="$2"; shift 2 ;; *) shift ;; esac
  done
  if [ -n "$f" ]; then jq -r "$f"; else cat; fi
}
fail_read() {
  printf 'eligibility service unavailable: https://fixture-user:fixture-password@example.invalid ghp_fixtureSecret123456\n' >&2
  exit 1
}
http() {
  local body="$1" link="${2:-}" etag
  etag="\"$(printf '%s\n%s' "$body" "$link" | git hash-object --stdin)\""
  if [ "$etag" = "$validator" ]; then
    printf '304 %s\n' "$endpoint" >> "$CASE/responses"
    printf 'HTTP/2.0 304\r\n\r\n'
    exit 1
  fi
  printf '200 %s\n' "$endpoint" >> "$CASE/responses"
  printf 'HTTP/2.0 200\r\nETag: %s\r\n' "$etag"
  if [ -n "$link" ]; then printf 'Link: %s\r\n' "$link"; fi
  printf '\r\n%s\n' "$body"
}
merged_history() {
  jq -cn --arg mode "$MODE" '
    {head:{ref:"changed",repo:{full_name:"o/r"}},merged_at:"2026-12-01T00:00:00Z"} as $merged |
    ($merged | .head.repo.full_name = "o/fork") as $fork |
    if $mode == "merged" then [$merged]
    elif $mode == "fork-before-merged" then [range(100) | $fork] + [$merged]
    elif $mode == "fork-only" then [$fork]
    elif $mode == "closed-only" then [$merged | .merged_at = null]
    else [] end'
}
case "${1:-} ${2:-}" in
  'pr list')
    branch=""; state=open; limit=30; prev=""
    for a in "$@"; do
      case "$prev" in --head) branch="$a" ;; --state) state="$a" ;; --limit) limit="$a" ;; esac
      prev="$a"
    done
    if [ "$state" = merged ]; then
      [ "$MODE" != merged-read-failure ] || fail_read
      if [ "$branch" = changed ]; then
        merged_history | jq --argjson limit "$limit" 'map(select(.merged_at != null)) | .[:$limit] |
          map({headRefName:.head.ref,isCrossRepository:(.head.repo.full_name != "o/r")})'
      else echo '[]'; fi
    elif [ -e "$CASE/pr-open" ] && [ "$branch" = changed ]; then
      echo '[{"number":9,"url":"https://github.com/o/r/pull/9","state":"OPEN","isDraft":true,"headRefName":"changed","headRefOid":"","baseRefName":"main","isCrossRepository":false}]'
    else echo '[]'; fi ;;
  'pr view')
    [ "$3" = 9 ] || exit 1
    jq -cn --arg h "$(git -C "$CASE/run" rev-parse HEAD)" \
      '{number:9,url:"https://github.com/o/r/pull/9",state:"OPEN",isDraft:false,headRefName:"changed",headRefOid:$h,baseRefName:"main",isCrossRepository:false}' | filter "$@" ;;
  'pr ready') [ "$3" = 9 ]; : > "$CASE/ready" ;;
  'pr comment') : ;;
  'api --include')
    endpoint="${*: -1}"; validator=""
    while [ "$#" -gt 1 ]; do
      if [ "$1" = -H ]; then validator="${2#If-None-Match: }"; shift; fi
      shift
    done
    case "$endpoint" in
      repos/o/r)
        [ "$MODE" != default-read-failure ] || fail_read
        http '{"default_branch":"main"}' ;;
      repos/o/r/rules/branches/main) http '[]' ;;
      repos/o/r/branches/main/protection/required_status_checks) http '{"strict":false}' ;;
      'repos/o/r/pulls?state=closed&head=o%3Achanged&per_page=100&page=1')
        [ "$MODE" != merged-read-failure ] || fail_read
        case "$MODE" in
          merged-invalid-read-failure) http '{}' ;;
          fork-before-merged|merged-partial-read-failure)
            http "$(merged_history | jq -c '.[:100]')" \
              "<https://api.github.com/${endpoint%&page=1}&page=2>; rel=\"next\"" ;;
          *) http "$(merged_history)" ;;
        esac
        ;;
      'repos/o/r/pulls?state=closed&head=o%3Achanged&per_page=100&page=2')
        [ "$MODE" != merged-partial-read-failure ] || fail_read
        http "$(merged_history | jq -c '.[100:]')" ;;
      'repos/o/r/pulls?state=open&per_page=100&page=1')
        if [ -e "$CASE/pr-open" ]; then
          http '[{"number":9,"html_url":"https://github.com/o/r/pull/9","state":"open","draft":true,"head":{"ref":"changed","sha":"","repo":{"full_name":"o/r"}},"base":{"ref":"main","repo":{"full_name":"o/r"}}}]'
        else http '[]'; fi ;;
      repos/o/r/pulls/9)
        http "$(jq -cn --arg h "$(git -C "$CASE/run" rev-parse HEAD)" \
          '{number:9,html_url:"https://github.com/o/r/pull/9",state:"open",draft:false,
            head:{ref:"changed",sha:$h,repo:{full_name:"o/r"}},base:{ref:"main",repo:{full_name:"o/r"}}}')" ;;
      repos/o/r/branches/changed)
        [ "$MODE" != protection-read-failure ] || fail_read
        if [ "$MODE" = protected ]; then http '{"protected":true}'; else http '{"protected":false}'; fi ;;
      *) exit 1 ;;
    esac ;;
  'api '*) echo '{}' ;;
  *) exit 1 ;;
esac
GH

# Stand-in for the recipe runner's agent step. The real loop supplies the
# working directory, reads live state and dispatches the chosen action.
cat > "$WORK/bin/agent" <<'AGENT'
#!/usr/bin/env bash
set -euo pipefail
case "${1:-} ${2:-} ${3:-}" in
  'recipe guidance show') echo '{"entries":[],"newest":""}'; exit 0 ;;
  'recipe run '*) ;;
  *) exit 1 ;;
esac
shift 3
turn=""; work=""
while [ "$#" -gt 0 ]; do
  case "$1" in
    --working-dir) work="$2"; shift 2 ;;
    -c) case "$2" in turn_dir=*) turn="${2#turn_dir=}" ;; esac; shift 2 ;;
    *) shift ;;
  esac
done
cd "$work"
jq -cn --arg t "${turn##*/}" --arg w "$PWD" \
  --arg b "$(git symbolic-ref -q --short HEAD || true)" \
  '{turn:$t,worktree:$w,branch:$b}' >> "$CASE/agent-calls"
action=continue
if [ "${turn##*/}" = 001 ]; then
  case "$MODE" in
    rename|pull-request|old-state)
      printf 'uncommitted\n' >> widget
      git branch -m changed
      if [ "$MODE" = pull-request ]; then
        git push -q origin changed
        : > "$CASE/pr-open"
      fi ;;
    new-branch|merged|fork-before-merged|fork-only|closed-only|protected|*-read-failure) git checkout -q -b changed main ;;
    removed) cd "$CASE/launch"; rm -rf -- "$CASE/run" ;;
    alias) git checkout -q -b changed--wt-1; git config branch.changed--wt-1.remote origin; git config branch.changed--wt-1.merge refs/heads/changed ;;
    default) git checkout -q main ;;
  esac
elif [ "${turn##*/}" = 002 ] && [ "$MODE" = pull-request ]; then
  action=mark-ready
elif [ "${turn##*/}" = 002 ] && [[ "$MODE" = protected || "$MODE" = fork-before-merged ]]; then
  action=continue
elif [ "${turn##*/}" = 002 ] && [[ "$MODE" = *-read-failure ]]; then
  # Directory access must not grant permission to write on the changed branch.
  action=mark-ready
else
  action=stop
fi
jq -cn --arg action "$action" \
  '{valid:true,action:$action,args:{text:"Fixture complete."},outcomes:[],why:"Exercise the next reading."}' > "$turn/decision.json"
AGENT
chmod 755 "$WORK/bin/gh" "$WORK/bin/agent"
export PATH="$WORK/bin:$PATH" AMPLIHACK_BIN="$WORK/bin/agent"

run_case() {
  export MODE="$1" CASE="$WORK/$1"
  mkdir -p "$CASE/launch" "$CASE/work" "$CASE/state"
  git init -q --bare -b main "$CASE/origin.git"
  git -C "$CASE/launch" init -q -b main
  git -C "$CASE/launch" config user.name Test
  git -C "$CASE/launch" config user.email test@example.invalid
  printf 'base\n' > "$CASE/launch/widget"
  git -C "$CASE/launch" add widget
  git -C "$CASE/launch" commit -qm base
  git -C "$CASE/launch" remote add origin https://github.com/o/r.git
  git -C "$CASE/launch" config "url.$CASE/origin.git.insteadOf" https://github.com/o/r.git
  git -C "$CASE/launch" push -q origin main
  git -C "$CASE/launch" symbolic-ref refs/remotes/origin/HEAD refs/remotes/origin/main
  git -C "$CASE/launch" worktree add -qb original "$CASE/run"
  # Release main for the default-branch fixture without changing the run.
  git -C "$CASE/launch" checkout -q --detach
  if [ "$MODE" = protected ] || [ "$MODE" = protection-read-failure ]; then
    git -C "$CASE/launch" push -q origin main:changed
  fi
  local head started
  head="$(git -C "$CASE/run" rev-parse HEAD)"; started="$(date -u +%Y-%m-%dT%H:%M:%SZ)"
  if [ "$MODE" != old-state ]; then
    jq -cn --arg w "$CASE/run" --arg h "$head" --arg t "$started" \
      '{schema_version:1,branch:"original",worktree:$w,source:"worktree_setup",base:"main",head:$h,started:$t}' > "$CASE/state/identity.json"
    cp "$CASE/state/identity.json" "$CASE/identity.before"
  fi
  if [ "$MODE" = pull-request ]; then
    echo '{"number":7,"branch":"original"}' > "$CASE/state/pr.json"
  fi
  export RECIPE_VAR_worktree_setup
  RECIPE_VAR_worktree_setup="$(jq -cn --arg w "$CASE/run" '{branch_name:"original",worktree_path:$w,base_branch:"main"}')"
  HOME="$HOME" TMPDIR="$CASE/work" RECIPE_VAR_repo_path="$CASE/launch" RECIPE_VAR_base_branch=main \
    bash "$TOOLS/autodrive_goal_loop.sh" --goal-tool autodrive_build_goal.sh \
      --goal-file skills/default-workflow/goal-build-pr.md --repo "$CASE/launch" --state-dir "$CASE/state" \
      </dev/null > "$CASE/out" 2> "$CASE/err" || { cat "$CASE/err" >&2; return 1; }
  local reading="$CASE/state/turns/002/reading.json"
  case "$MODE" in
    rename|new-branch|pull-request|old-state|alias|fork-only|closed-only)
      jq -e --arg w "$CASE/run" '.goal.worktree == $w and .goal.run.branch == "changed" and .goal.run.identity_check == "ok"' "$reading" >/dev/null
      jq -e '.branch == "changed" and .previous_branch == "original" and .source == "followed"' "$CASE/state/identity.json" >/dev/null
      jq -se --arg w "$CASE/run" '.[1].worktree == $w and (.[1].branch == "changed" or .[1].branch == "changed--wt-1")' "$CASE/agent-calls" >/dev/null
      if [ "$MODE" != old-state ]; then
        jq -e --arg h "$head" --arg t "$started" '.head == $h and .started == $t' "$CASE/state/identity.json" >/dev/null
      fi
      if [ "$MODE" = rename ] || [ "$MODE" = pull-request ] || [ "$MODE" = old-state ]; then
        test "$(cat "$CASE/run/widget")" = $'base\nuncommitted'
        test -n "$(git -C "$CASE/run" diff -- widget)"
      fi
      if [ "$MODE" = pull-request ]; then
        jq -e '.goal.prs.own == 9 and .goal.prs.how_found == "branch"' "$reading" >/dev/null
        jq -e '.number == 9 and .branch == "changed"' "$CASE/state/pr.json" >/dev/null
        jq -e '.outcome == "already-ready" and .pr == 9' "$CASE/state/turns/002/result.json" >/dev/null
        test -e "$CASE/ready"
      fi ;;
    removed)
      jq -e --arg w "$CASE/state/no-worktree" '.goal.worktree == $w and .goal.run.worktree.present == false and .goal.run.local_head_from == "local-branch"' "$reading" >/dev/null
      jq -se --arg w "$CASE/state/no-worktree" '.[1].worktree == $w' "$CASE/agent-calls" >/dev/null
      test ! -d "$CASE/run" ;;
    merged|fork-before-merged|protected|default)
      jq -e '.goal.run.branch == "original" and .goal.run.observed_branch != "original" and .goal.run.branch_follow.error != null' "$reading" >/dev/null
      cmp "$CASE/identity.before" "$CASE/state/identity.json"
      if [[ "$MODE" = protected || "$MODE" = fork-before-merged ]]; then
        jq -e '.goal.run.branch == "original" and .goal.run.branch_follow.error != null' \
          "$CASE/state/turns/003/reading.json" >/dev/null
        local endpoint=repos/o/r/branches/changed
        if [ "$MODE" = fork-before-merged ]; then
          endpoint='repos/o/r/pulls?state=closed&head=o%3Achanged&per_page=100&page=2'
        fi
        grep -Fqx -- "200 $endpoint" "$CASE/responses" >/dev/null
        grep -Fqx -- "304 $endpoint" "$CASE/responses" >/dev/null
        grep -F -- "If-None-Match:" "$CASE/gh-calls" | grep -F -- "$endpoint" >/dev/null
        grep -Fqx -- '304 repos/o/r/rules/branches/main' "$CASE/responses" >/dev/null
        grep -Fqx -- '304 repos/o/r/branches/main/protection/required_status_checks' "$CASE/responses" >/dev/null
      fi
      ;;
    *-read-failure)
      jq -e --arg w "$CASE/run" '.goal.worktree == $w and .goal.run.branch == "original"
        and .goal.run.observed_branch == "changed" and .goal.run.worktree.usable == false
        and (.goal.run.branch_follow.error | type == "string" and length > 0)' "$reading" >/dev/null
      jq -se --arg w "$CASE/run" '.[1].worktree == $w and .[1].branch == "changed"' "$CASE/agent-calls" >/dev/null
      cmp "$CASE/identity.before" "$CASE/state/identity.json"
      jq -e '.outcome == "refused"' "$CASE/state/turns/002/result.json" >/dev/null
      if grep -Eq -- 'fixture-user|fixture-password|ghp_fixtureSecret123456' "$CASE/state/turns/002/reading.json"; then
        echo 'FAIL: unsanitised eligibility error reached the reading' >&2; return 1
      fi
      if grep -Eq -- '^pr (ready|create|edit|comment) ' "$CASE/gh-calls"; then
        echo 'FAIL: eligibility failure permitted a GitHub write' >&2; return 1
      fi ;;
  esac
  echo "PASS $MODE"
}

if [ "$#" -eq 0 ]; then
  set -- rename new-branch pull-request removed alias old-state merged fork-before-merged fork-only closed-only protected default \
    default-read-failure protection-read-failure merged-read-failure merged-invalid-read-failure merged-partial-read-failure
fi
for scenario in "$@"; do
  run_case "$scenario"
done
