#!/usr/bin/env bash
# Static recipe parsing, shell portability, and fail-safe parser contracts.
# Agent recovery and real platform actions require separate runtime evidence.
set -uo pipefail

# This test runs inside auto-drive's own qa-team step, whose recipe runner
# exports every step output as AUTODRIVE_*/upper-case and RECIPE_VAR_* names.
# The step bodies once read the bare AUTODRIVE_TOOLS_DIR first and
# RECIPE_VAR_autodrive_tools_dir second,
# so an inherited AUTODRIVE_TOOLS_DIR overrode the per-case tools dir and
# MERGEREADY-no-round-tool found the real tool (PR #1588 round-1 QA, #1607).
# They now read RECIPE_VAR_ only (#1561), and every case sets what it needs.
# By default the test still starts from none of the caller's run context, so
# a developer's shell cannot change its result. AUTODRIVE_TEST_KEEP_INHERITED=1
# skips this removal only (test-only; the #1551 merge guard below and the gh
# stubs stay), which proves the step bodies ignore the inherited names.
if [ "${AUTODRIVE_TEST_KEEP_INHERITED:-}" != "1" ]; then
  while IFS= read -r _inherited; do
    case "${_inherited}" in AUTODRIVE_*|RECIPE_VAR_*) unset "${_inherited}" ;; esac
  done < <(compgen -e)
  unset _inherited
fi
# The same goes for the #1551 gh merge guard. An auto-drive run exports
# BASH_ENV=<guard>/bash-env and AMPLIHACK_MERGE_GUARD=1 to every bash in it,
# this one included, and bash-env has already run before this line: it put
# the guard first on PATH and defined a `gh` function. Left in place, every
# gate this test starts sources it too, and the shim refuses the stub merge
# (PR #1644 crusty round 11: GATE-merge-79 and 1551-gate-merges-under-guard
# failed inside auto-drive). The 1551 cases put the guard back on their own
# command (GUARD_1551). auto_drive_contract_shell_test_passes runs this under
# the guard's environment so a regression here fails `cargo test`.
unset BASH_ENV ENV AMPLIHACK_MERGE_GUARD AMPLIHACK_MERGE_GUARD_USER_BASH_ENV
unset -f gh 2>/dev/null || true
_path=""
while IFS= read -r -d: _entry; do
  case "${_entry}" in */gh-merge-guard|*/gh-merge-guard/) ;; *) _path="${_path:+${_path}:}${_entry}" ;; esac
done <<< "${PATH}:"
PATH="${_path}"; export PATH
unset _path _entry

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd)"
RECIPES="${REPO_ROOT}/amplifier-bundle/recipes"
TOOLS="${REPO_ROOT}/amplifier-bundle/tools"
SKILL="${REPO_ROOT}/amplifier-bundle/skills/auto-drive-to-merge/SKILL.md"

# #3129: the goal loop's recipes and tools first; the old loop recipes and
# tools stay listed because they are one-release aliases (#3049).
AUTODRIVE_RECIPES=(
  auto-drive-to-merge auto-drive-light autodrive-goal-loop autodrive-goal-turn
  autodrive-build autodrive-crusty-round autodrive-handoff
  autodrive-crusty-loop autodrive-merge-evidence autodrive-merge-round
  autodrive-merge-loop autodrive-finalize
)
AUTODRIVE_TOOLS=(autodrive_goal_loop.sh autodrive_goal_turn.sh autodrive_goal_lib.sh autodrive_pr_goal.sh autodrive_pr_reading.sh
  autodrive_refusal.sh autodrive_budget.sh autodrive_progress.sh autodrive_crusty_rereview.sh autodrive_done_override.sh autodrive_escalate.sh autodrive_loop.sh autodrive_merge_message.sh autodrive_merge.sh autodrive_round_word.sh
  autodrive_platform_facts.sh autodrive_pr_head.sh autodrive_qa_evidence.sh autodrive_round_evidence.sh autodrive_state.sh
  autodrive_trust.sh autodrive_unmerged.sh autodrive_worktree_guard.sh)
# merge-round step-00-tools-dir finds the tools once and every later step of
# the round reads the directory from its output. A scalar output reaches bash
# as RECIPE_VAR_<output> and as the upper-case name (recipe-runner 0.3.8,
# context.rs shell_env_vars); the step bodies run here get the first form. A
# case that needs another directory, or none, sets it on its own command.
export RECIPE_VAR_autodrive_tools_dir="${TOOLS}"
STATE_HELPER="${TOOLS}/autodrive_state.sh"
# The range and qa evidence checks are new in #1517 too. A missing file fails
# the sections that use it (5k, 6f to 6h) and every other section still runs.
TRUST_HELPER="${TOOLS}/autodrive_trust.sh"

for r in "${AUTODRIVE_RECIPES[@]}"; do
  [[ -f "${RECIPES}/${r}.yaml" ]] || { echo "HARNESS-ERROR: missing ${RECIPES}/${r}.yaml" >&2; exit 2; }
done
for t in "${AUTODRIVE_TOOLS[@]}"; do
  [[ -f "${TOOLS}/${t}" ]] || { echo "HARNESS-ERROR: missing ${TOOLS}/${t}" >&2; exit 2; }
done
command -v git >/dev/null 2>&1 || { echo "HARNESS-ERROR: git is required to hash crusty round records" >&2; exit 2; }
REAL_GIT="$(command -v git)"
# Every git repository this test creates is isolated from the host: no global
# or system config (so no template hooks, hooksPath or credential helper), and
# a fixed identity passed through the environment.
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1 GIT_TERMINAL_PROMPT=0
export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@example.invalid GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@example.invalid
[[ -f "${SKILL}" ]] || { echo "HARNESS-ERROR: missing ${SKILL}" >&2; exit 2; }

# The verdict pipeline runs through `orch helper`. Prefer a binary built from
# THIS tree, in target/ or under CARGO_TARGET_DIR, over an older installed one
# that may be first on PATH.
# The gates read verdicts with `extract-json --require-field` (issue #1337,
# PR #1347). A binary without that flag would silently exercise a different,
# fail-open pipeline, so it is part of what "supports the helper" means.
supports_helper() {
  printf '{"a":"b"}' | "$1" orch helper extract-field --field a --default X >/dev/null 2>&1 \
    && printf '{"a":"b"}' | "$1" orch helper extract-json --require-field a >/dev/null 2>&1
}
REAL_AMPLIHACK=""
for cand in "${REPO_ROOT}/target/release/amplihack" "${REPO_ROOT}/target/debug/amplihack" \
            "${CARGO_TARGET_DIR:+${CARGO_TARGET_DIR}/release/amplihack}" \
            "${CARGO_TARGET_DIR:+${CARGO_TARGET_DIR}/debug/amplihack}" \
            "$(command -v amplihack 2>/dev/null || true)"; do
  [[ -n "${cand}" && -x "${cand}" ]] || continue
  if supports_helper "${cand}"; then REAL_AMPLIHACK="${cand}"; break; fi
done
[[ -n "${REAL_AMPLIHACK}" ]] || {
  echo "HARNESS-ERROR: no 'amplihack' providing 'orch helper extract-json --require-field'." >&2
  echo "  Build it with: cargo build -p amplihack --bin amplihack" >&2; exit 2; }
export REAL_AMPLIHACK
echo "amplihack binary: ${REAL_AMPLIHACK}"

for recipe in "${AUTODRIVE_RECIPES[@]}"; do
  "$REAL_AMPLIHACK" recipe show "$RECIPES/$recipe.yaml" >/dev/null || exit 1
done
for tool in "$TOOLS"/autodrive_*.sh; do
  bash -n "$tool" || exit 1
  # GNU-only `chmod MODE -- PATH`; the portable `chmod -- MODE PATH` (#2257) passes.
  if sed '/^[[:space:]]*#/d' "$tool" | grep -E '/proc/|chmod[[:space:]]+[^-[:space:];][^[:space:];]*[[:space:]]+--([[:space:]]|$)' >/dev/null; then
    echo "FAIL: platform-specific prerequisite in $tool" >&2; exit 1
  fi
done
for retired in "$TOOLS/autodrive_merge_gate.sh" "$TOOLS/gh-merge-guard/gh" "$TOOLS/autodrive_merge_ready_files.sh"; do
  [ ! -e "$retired" ] || { echo "FAIL: retired dependency $retired" >&2; exit 1; }
done
# Crusty still fails safe, and the shared evaluator retains its exact tokens.
[ "$(printf '%s' 'unreadable' | "$REAL_AMPLIHACK" orch helper normalise-loop-verdict)" = STUCK ] || exit 1
printf '%s\n' 'PASS: agentic recipes parse, local shell is portable, and malformed loop verdict blocks.'

# #2742: exercise the recipe's Bash command with the real structured-output
# helpers and a recording gh. Keep every case off the network.
(
  set -e
  fixture="$(mktemp -d "${TMPDIR:-/tmp}/crusty-post-test.XXXXXX")"
  trap 'rm -rf -- "$fixture"' EXIT
  mkdir "$fixture/bin" "$fixture/tmp"
  export fixture TMPDIR="$fixture/tmp" AMPLIHACK_BIN="$REAL_AMPLIHACK"
  export AUTODRIVE_LAUNCH_TOOLS="$TOOLS"
  unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE
  cd "$fixture"
  git init -q
  git config remote.origin.url 'https://github.com/example/crusty.git'
  export PATH="$fixture/bin:$PATH" GH_HOST=wrong.invalid GH_REPO=wrong/repo
  recipe="$RECIPES/autodrive-crusty-round.yaml"
  step() {
    awk -v step_id="$1" '$0 == "  - id: \"" step_id "\"" { found=1; next }
      /^  - id: / { found=0 } found && (/^    [a-z_]+:/ || /^      [^ ]/) { print }' "$recipe"
  }
  post_step="$(step step-03c-post-verdict)"
  for line in '    type: "bash"' '    working_dir: "{{repo_path}}"' '    parse_json: false' \
      '    output: "crusty_verdict_posted"' "    condition: \"autodrive_dry_run != 'true'\""; do
    grep -Fxq "$line" <<< "$post_step"
  done
  ! grep -Eq '^    (agent|model|prompt|env):' <<< "$post_step" || exit 1
  for id in step-01-round-context step-02b-assess-review-changes; do
    grep -Fxq '    type: "agent"' <<< "$(step "$id")"
  done
  post_command="$(sed -n 's/^      //p' <<< "$post_step")"
  record_command="$(step step-06-write-round-record | sed -n 's/^      //p')"
  cat > bin/gh <<'GH'
#!/usr/bin/env bash
set -eu
[[ "$GH_HOST:$GH_REPO:$GH_PAGER:$GH_PROMPT_DISABLED" == github.com:github.com/example/crusty:cat:1 ]]
set_body() {
  [[ "$(LC_ALL=C ls -ld -- "$1")" == -rw-------* ]] || exit 98
  cp -- "$1" "$fixture/$2"
}
case "$*" in
  'api user')
    echo user >> "$fixture/calls"
    if [ -n "${posting_identity:-}" ]; then
      printf '%s\n' "$posting_identity"
    else
      printf '%s\n' '{"login":"reviewer"}'
    fi
    exit "${user_status:-0}" ;;
  'api repos/example/crusty/issues/42/comments --paginate')
    echo read >> "$fixture/calls"
    cat "$fixture/pages"
    exit "${read_status:-0}" ;;
  'pr comment 42 --body-file -')
    echo primary >> "$fixture/calls"
    printf '%s:%s\n' "${AMPLIHACK_SESSION_DEPTH:-}" "${AMPLIHACK_MAX_DEPTH:-}" > "$fixture/depths"
    files=("$TMPDIR"/crusty-verdict.*/body.*)
    [[ "${#files[@]}" == 1 ]]
    set_body "${files[0]}" source
    cat > "$fixture/primary"
    cmp "$fixture/source" "$fixture/primary"
    if [ "${primary_status:-0}" -eq 0 ]; then
      printf '%s\n' "${primary_stdout-https://github.com/example/crusty/pull/42#issuecomment-101}"
    elif [ -n "${primary_stdout:-}" ]; then
      printf '%s\n' "$primary_stdout"
    fi
    if [ -n "${diagnostic:-}" ]; then printf '%s\n' "$diagnostic" >&2; fi
    exit "${primary_status:-0}" ;;
  'api repos/example/crusty/issues/42/comments -F body=@'*)
    [[ "$#" == 4 ]]
    echo rest >> "$fixture/calls"
    set_body "${4#body=@}" rest
    cmp "$fixture/primary" "$fixture/rest"
    if [ "${rest_status:-0}" -eq 0 ]; then
      default_receipt='{"id":102,"html_url":"https://github.com/example/crusty/pull/42#issuecomment-102"}'
      printf '%s' "${rest_stdout-$default_receipt}"
    fi
    exit "${rest_status:-0}" ;;
  *) echo unexpected >> "$fixture/calls"; exit 98 ;;
esac
GH
  chmod +x bin/gh

  head40=0123456789abcdef0123456789abcdef01234567
  head64=0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef
  round_label=turn-022
  older="$(jq -cn --arg head "$head64" '{crusty_verdict:"CLEAN",reviewed_head_sha:$head,concerns:[{id:"old",summary:"stale"}]}')"
  review() { jq -cn --arg head "$1" '{crusty_verdict:"CLEAN",reviewed_head_sha:$head}'; }
  export RECIPE_VAR_crusty_round_context="{\"pr\":\"42\",\"head_sha\":\"$head64\",\"round_label\":\"$round_label\"}"
  export RECIPE_VAR_crusty_verdict='{"crusty_verdict":"CLEAN","concern_count":0}'
  export RECIPE_VAR_crusty_review="$(review "$head40")"
  export RECIPE_VAR_review_change_assessment="$(review "$head64")"
  printf '[]\n' > pages

  run_post() {
    local name="$1" posted="$2" sha="$3" calls="$4" rc=0 expected_rc=0
    shift 4
    : > calls
    rm -f -- primary rest source
    # Compare exact bodies against synthetic environment data only.
    env -i PATH="$PATH" TMPDIR="$TMPDIR" fixture="$fixture" AMPLIHACK_BIN="$AMPLIHACK_BIN" \
      HOME="$fixture" AMPLIHACK_SKIP_AUTO_INSTALL=true \
      AUTODRIVE_LAUNCH_TOOLS="$AUTODRIVE_LAUNCH_TOOLS" GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_SYSTEM=/dev/null \
      AUTODRIVE_GOAL_CONTRACT=1 GIT_TERMINAL_PROMPT=0 \
      AMPLIHACK_NONINTERACTIVE=1 GIT_PAGER=cat GH_PAGER=cat PAGER=cat LESS=FRX \
      GH_HOST="$GH_HOST" GH_REPO="$GH_REPO" \
      RECIPE_VAR_pr_number=42 PR_NUMBER=42 RECIPE_VAR_crusty_round_context__pr=42 \
      RECIPE_VAR_autodrive_round_label="$round_label" AUTODRIVE_ROUND_LABEL="$round_label" \
      RECIPE_VAR_crusty_round_context__round_label="$round_label" \
      RECIPE_VAR_crusty_round_context="$RECIPE_VAR_crusty_round_context" \
      RECIPE_VAR_crusty_verdict="$RECIPE_VAR_crusty_verdict" RECIPE_VAR_crusty_review="$RECIPE_VAR_crusty_review" \
      RECIPE_VAR_review_change_assessment="$RECIPE_VAR_review_change_assessment" \
      "$@" bash -c "$post_command" >out 2>err || rc=$?
    if [ "$posted" = terminal ]; then
      expected_rc=79
      : > expected-out
    else
      printf '{"verdict_posted":"%s","head_sha":"%s"}\n' "$posted" "$sha" >expected-out
    fi
    [[ "$rc" -eq "$expected_rc" ]] && cmp expected-out out && [[ "$(paste -sd ' ' calls)" == "$calls" ]] &&
      [[ -z "$(ls -A "$TMPDIR")" ]] && [ ! -e injected ] || {
        printf 'FAIL: Crusty verdict post case %s (exit %s, expected %s)\n' "$name" "$rc" "$expected_rc" >&2
        cat calls err >&2
        return 1
      }
  }

  selected="$(jq -cn --arg head "$head40" --arg id $'<!-- first\r\nsecond' \
    --arg summary $'Crusty verdict: `touch injected` $(touch injected)\r\nnext\nline' \
    '{crusty_verdict:"CONCERNS",reviewed_head_sha:$head,concerns:[{id:$id,summary:$summary},{id:"last",summary:"kept"}]}')"
  run_post selected-review true "$head40" 'user read primary' \
    RECIPE_VAR_crusty_review="$(printf 'Prose with a verdict\n%s\n%s\n%s\n' "$older" "$selected" "{\"reviewed_head_sha\":\"$head64\"}")"
  printf 'Crusty verdict: CLEAN at %s\n\n    %s\n    %s\n' "$head40" \
    '<!-- first second: > Crusty verdict: `touch injected` $(touch injected) next line' 'last: kept' > expected-body
  cmp expected-body primary
  [ ! -s err ]

  flag_review="$(jq -c '.concerns = [{id:"flag-handling",summary:"Posting uses dry-run=false with no-merge=true."}]' \
    <<< "$RECIPE_VAR_crusty_review")"
  flag_env=(RECIPE_VAR_crusty_review="$flag_review" RECIPE_VAR_autodrive_dry_run=false AUTODRIVE_DRY_RUN=false
    RECIPE_VAR_no_merge=true NO_MERGE=true AUTODRIVE_GUIDANCE_UNKNOWN=false)
  printf 'Crusty verdict: CLEAN at %s\n\n    flag-handling: Posting uses dry-run=false with no-merge=true.\n' \
    "$head40" > expected-body
  for skip_auto_install in 1 true; do
    run_post "public-flags-$skip_auto_install" true "$head40" 'user read primary' \
      "${flag_env[@]}" AMPLIHACK_SKIP_AUTO_INSTALL="$skip_auto_install"
    diff -u expected-body primary
    [ ! -s err ]
  done

  # A credential variable is screened only when its value is at least eight
  # characters, so a short value that happens to appear in a summary is kept.
  for credential in false true; do
    run_post "short-credential-matches-flag-$credential" true "$head40" 'user read primary' \
      "${flag_env[@]}" SYNTHETIC_PASSWORD="$credential"
    diff -u expected-body primary
    [ ! -s err ]
  done
  printf 'Crusty verdict: CLEAN at %s\n\n    flag-handling: [Concern details withheld]\n' "$head40" > expected-body
  warning='WARNING: Crusty verdict post: one or more concern IDs or summaries were withheld.'
  printf '%s\n' "$warning" > expected-err
  run_post credential-matches-flag true "$head40" 'user read primary' \
    "${flag_env[@]}" SYNTHETIC_PASSWORD=no-merge=true
  diff -u expected-body primary
  cmp expected-err err

  # Run the actual Bash step in isolation so the launcher provides its own
  # depth settings. The preceding agent steps are represented by their outputs.
  {
    printf '%s\n' 'name: "crusty-poster-depth-test"' 'description: "Exercise runner depth metadata"' \
      'version: "1.0.0"' 'steps:' '  - id: "step-03c-post-verdict"'
    printf '%s\n' "$post_step"
  } > poster.yaml
  depth_review="$(jq -c '.crusty_verdict = "CONCERNS" | .concerns = [
    {id:"step-03c-loses-verdict-details",summary:"Step 03c drops the details."},
    {id:"step-01-and-02-lose-context",summary:"Steps 01 and 02 drop the context."}
  ]' <<< "$RECIPE_VAR_crusty_review")"
  run_post_recipe() {
    : > calls
    rm -f -- primary source depths
    env -i PATH="$PATH" HOME="$fixture" TMPDIR="$TMPDIR" fixture="$fixture" \
      AMPLIHACK_BIN="$AMPLIHACK_BIN" AMPLIHACK_SKIP_AUTO_INSTALL=1 AMPLIHACK_RUST_RUNTIME=1 AMPLIHACK_DEPTH=1 \
      GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_SYSTEM=/dev/null GIT_TERMINAL_PROMPT=0 \
      RECIPE_RUNNER_RS_PATH="${RECIPE_RUNNER_RS_PATH:-}" \
      "$@" "$REAL_AMPLIHACK" recipe run "$fixture/poster.yaml" --fresh --no-detach --format json \
      -c "repo_path=$fixture" -c "autodrive_launch_tools=$TOOLS" -c autodrive_dry_run=false \
      -c "crusty_round_context=$RECIPE_VAR_crusty_round_context" \
      -c "crusty_review=$depth_review" -c 'crusty_verdict={"crusty_verdict":"CONCERNS"}' >out 2>err || {
        cat err >&2
        return 1
      }
    if ! jq -e --arg head "$head40" '.success and
      (.step_results[0].output | fromjson) == {verdict_posted:"true",head_sha:$head}' out >/dev/null ||
      [[ "$(paste -sd ' ' calls)" != 'user read primary' || ! "$(cat depths)" =~ ^[12]:3$ ]]; then
      cat out err calls depths >&2
      return 1
    fi
  }
  depth_concern='step-03c-loses-verdict-details: Step 03c drops the details.'
  session_concern='step-01-and-02-lose-context: Steps 01 and 02 drop the context.'
  withheld_concern='[Concern ID withheld]: [Concern details withheld]'
  printf 'Crusty verdict: BLOCKING at %s\n\n    %s\n    %s\n' \
    "$head40" "$depth_concern" "$session_concern" > expected-body
  run_post_recipe
  diff -u expected-body primary

  # Short credential values and non-credential settings never withhold.
  run_post_recipe SYNTHETIC_PASSWORD=3
  diff -u expected-body primary
  run_post non-credential-depth true "$head40" 'user read primary' RECIPE_VAR_crusty_review="$depth_review" \
    'RECIPE_VAR_crusty_verdict={"crusty_verdict":"CONCERNS"}' AMPLIHACK_MAX_DEPTH=03c
  diff -u expected-body primary
  [ ! -s err ]

  printf 'Crusty verdict: BLOCKING at %s\n\n    %s\n    %s\n' \
    "$head40" '[Concern ID withheld]: Step 03c drops the details.' "$session_concern" > expected-body
  run_post_recipe SYNTHETIC_TOKEN=loses-verdict
  diff -u expected-body primary

  round_review="$(jq -c '.crusty_verdict = "CONCERNS" | .concerns = [
    {id:"pr-42-missing-evidence",summary:"PR #42 is missing the test evidence."},
    {id:"turn-022-missing-context",summary:"The record for turn-022 omits the review context."}
  ]' <<< "$RECIPE_VAR_crusty_review")"
  round_env=(RECIPE_VAR_crusty_review="$round_review" 'RECIPE_VAR_crusty_verdict={"crusty_verdict":"CONCERNS"}')
  pr_concern='pr-42-missing-evidence: PR #42 is missing the test evidence.'
  round_concern='turn-022-missing-context: The record for turn-022 omits the review context.'
  printf 'Crusty verdict: BLOCKING at %s\n\n    %s\n    %s\n' "$head40" "$pr_concern" "$round_concern" > expected-body
  run_post public-round-metadata true "$head40" 'user read primary' "${round_env[@]}"
  diff -u expected-body primary
  [ ! -s err ]

  # Seven characters is below the floor; the eight-character label is screened.
  for setting in SYNTHETIC_PASSWORD=42 SYNTHETIC_PASSWORD=turn-02 \
      PR_NUMBER="$round_label" AUTODRIVE_ROUND_LABEL=42 RECIPE_VAR_branch=turn-022-missing \
      GIT_AUTHOR_NAME=turn-022-missing; do
    run_post "unscreened-$setting" true "$head40" 'user read primary' "${round_env[@]}" "$setting"
    diff -u expected-body primary
    [ ! -s err ]
  done

  printf 'Crusty verdict: BLOCKING at %s\n\n    %s\n    %s\n' "$head40" "$pr_concern" "$withheld_concern" > expected-body
  for setting in SYNTHETIC_PASSWORD="$round_label" API_KEY="$round_label" AUTH_HEADER="$round_label"; do
    run_post "credential-matches-round-label-$setting" true "$head40" 'user read primary' \
      "${round_env[@]}" "$setting"
    diff -u expected-body primary
    cmp expected-err err
  done

  count_review="$(jq -c '.crusty_verdict = "CONCERNS" | .concerns = [
    {id:"step-01-exits-early",summary:"The crusty hook exits with status 1 after step 00 and the verdict is CONCERNS."}
  ]' <<< "$RECIPE_VAR_crusty_review")"
  # The runner exports both the step-03 object and its flattened fields.
  count_env=(RECIPE_VAR_crusty_review="$count_review"
    'RECIPE_VAR_crusty_verdict={"crusty_verdict":"CONCERNS","verdict_source":"crusty","concern_count":1}'
    RECIPE_VAR_crusty_verdict__crusty_verdict=CONCERNS RECIPE_VAR_crusty_verdict__verdict_source=crusty
    RECIPE_VAR_crusty_verdict__concern_count=1)
  run_post public-verdict-metadata true "$head40" 'user read primary' "${count_env[@]}"
  printf 'Crusty verdict: BLOCKING at %s\n\n    %s\n' "$head40" \
    'step-01-exits-early: The crusty hook exits with status 1 after step 00 and the verdict is CONCERNS.' > expected-body
  diff -u expected-body primary
  [ ! -s err ]

  for setting in SYNTHETIC_PASSWORD=0 SYNTHETIC_PASSWORD=1 AUTODRIVE_GOAL_CONTRACT=0 GIT_TERMINAL_PROMPT=1 \
      AMPLIHACK_NONINTERACTIVE=0 CARGO_INCREMENTAL=0 RUST_BACKTRACE=1 LC_ALL=C AMPLIHACK_AGENT_BINARY=claude; do
    run_post "keep-$setting" true "$head40" 'user read primary' "${count_env[@]}" "$setting"
    diff -u expected-body primary
    [ ! -s err ]
  done

  pager_review="$(jq -c '.concerns = [{id:"pager-output",summary:"Truncated output with LESS set to FRX."}]' \
    <<< "$RECIPE_VAR_crusty_review")"
  run_post public-pager-defaults true "$head40" 'user read primary' RECIPE_VAR_crusty_review="$pager_review"
  printf 'Crusty verdict: CLEAN at %s\n\n    pager-output: Truncated output with LESS set to FRX.\n' \
    "$head40" > expected-body
  diff -u expected-body primary
  [ ! -s err ]

  for setting in SYNTHETIC_PASSWORD=cat SYNTHETIC_PASSWORD=FRX PAGER=Truncated; do
    run_post "keep-$setting" true "$head40" 'user read primary' RECIPE_VAR_crusty_review="$pager_review" "$setting"
    diff -u expected-body primary
    [ ! -s err ]
  done

  # The runner restores spilled values with a Bash read into a shell variable.
  printf '%0131072d\n%s\n' 0 "$RECIPE_VAR_crusty_review" > large-review
  post_command=$'unset RECIPE_VAR_crusty_review\nIFS= read -r -d \'\' RECIPE_VAR_crusty_review < "$fixture/large-review" || :\n'"$post_command" \
    run_post spilled-review true "$head40" 'user read primary'

  run_post minor true "$head64" 'user read primary' \
    RECIPE_VAR_crusty_verdict='{"crusty_verdict":"MINOR_ONLY"}' \
    RECIPE_VAR_crusty_verdict__crusty_verdict=CLEAN \
    RECIPE_VAR_crusty_review="$(jq -c '.concerns = null' <<< "$(review "$head64")")"
  printf 'Crusty verdict: MINOR_ONLY at %s\n\n' "$head64" > expected-body
  cmp expected-body primary
  for word in CONCERNS $'CLEAN\n' 'clean'; do
    run_post blocking true "$head40" 'user read primary' \
      RECIPE_VAR_crusty_verdict="$(jq -cn --arg word "$word" '{crusty_verdict:$word}')"
    printf 'Crusty verdict: BLOCKING at %s\n\n' "$head40" > expected-body
    cmp expected-body primary
  done
  run_post missing-current-verdict true "$head40" 'user read primary' \
    RECIPE_VAR_crusty_verdict='{}' RECIPE_VAR_crusty_verdict__crusty_verdict=CLEAN
  cmp expected-body primary

  for bad_head in '' "${head40}a" "${head40}"$'\n' "${head40%?}A"; do
    run_post bad-head false '' '' RECIPE_VAR_crusty_review="$(review "$bad_head")"
  done
  run_post missing-head false '' '' RECIPE_VAR_crusty_review='{"crusty_verdict":"CLEAN"}'
  run_post non-string-head false '' '' RECIPE_VAR_crusty_review='{"crusty_verdict":"CLEAN","reviewed_head_sha":123}'
  for context in '{"pr":"0"}' '{"pr":"42\n"}' '{"pr":"42; touch injected"}' '{"pr":"42"} {"pr":"43"}'; do
    run_post invalid-pr false "$head40" '' RECIPE_VAR_crusty_round_context="$context"
  done
  for concerns in false '{}' '[{"id":"","summary":"missing id"}]' '[{"id":"good","summary":"kept"},{"id":"bad"}]'; do
    run_post invalid-concerns false "$head40" '' \
      RECIPE_VAR_crusty_review="$(jq -c --argjson concerns "$concerns" '.concerns = $concerns' <<< "$RECIPE_VAR_crusty_review")"
  done

  first="Crusty verdict: CLEAN at $head40"
  page() { jq -cn --arg login "$1" --arg body "$2" '[{user:{login:$login},body:$body}]'; }
  { page other "$first"; page reviewer "intro"$'\n'"$first"; page reviewer "$first extra"; } > pages
  run_post impostors true "$head40" 'user read primary'
  page reviewer "$first"$'\n\nkept' >> pages
  run_post duplicate-on-later-page true "$head40" 'user read'

  export AUTODRIVE_ROUND_RECORD="$fixture/round.json"
  export RECIPE_VAR_reviewed_head_sha="$head40" RECIPE_VAR_crusty_fix_evidence="{\"head_sha\":\"$head40\"}"
  RECIPE_VAR_crusty_verdict_posted="$(cat out)" RECIPE_VAR_autodrive_dry_run=false bash -c "$record_command" >/dev/null
  grep -Fxq "CLEAN $head40" crusty-verdict-posted.txt
  rm -- crusty-verdict-posted.txt
  printf 'invalid page\n' >> pages
  run_post malformed-later-page false "$head40" 'user read'
  RECIPE_VAR_crusty_verdict_posted="$(cat out)" RECIPE_VAR_autodrive_dry_run=false bash -c "$record_command" >/dev/null
  [ ! -e crusty-verdict-posted.txt ]

  printf '[]\n' > pages
  run_post bad-identity false "$head40" user posting_identity='{"login":"reviewer\n"}'
  run_post failed-read false "$head40" 'user read' read_status=1
  run_post rate-limit true "$head40" 'user read primary rest' primary_status=1 \
    'diagnostic=GraphQL: API rate limit already exceeded for user ID 1.'
  run_post rejected true "$head40" 'user read primary rest' primary_status=1 \
    'diagnostic=GraphQL: Resource not accessible by integration (addComment)'
  run_post transport false "$head40" 'user read primary' primary_status=1 'diagnostic=connection reset by peer'
  run_post uncertain false "$head40" 'user read primary' primary_status=1 \
    'diagnostic=GraphQL: Something went wrong while executing your query'
  run_post rest-rate-limit false "$head40" 'user read primary' primary_status=1 'diagnostic=HTTP 429: API rate limit exceeded'
  run_post rate-limit-transport false "$head40" 'user read primary' primary_status=1 \
    'diagnostic=GraphQL: HTTP 502 while checking the rate limit'
  run_post mixed-diagnostic false "$head40" 'user read primary' primary_status=1 \
    diagnostic=$'GraphQL: API rate limit exceeded\nconnection reset'
  run_post partial-response false "$head40" 'user read primary' primary_status=1 \
    primary_stdout='unconfirmed response' 'diagnostic=GraphQL: API rate limit exceeded'
  run_post terminal-identity terminal "$head40" user user_status=79
  run_post terminal-read terminal "$head40" 'user read' read_status=79
  run_post terminal-primary terminal "$head40" 'user read primary' primary_status=79 'diagnostic=GraphQL: API rate limit exceeded'
  run_post terminal-rest terminal "$head40" 'user read primary rest' primary_status=1 \
    'diagnostic=GraphQL: API rate limit exceeded' rest_status=79
  run_post failed-rest false "$head40" 'user read primary rest' primary_status=1 \
    'diagnostic=GraphQL: API rate limit exceeded' rest_status=1

  for receipt in '' '{"html_url":null}' 'not a comment receipt' \
      'https://github.com/example/crusty/pull/42' \
      'https://github.com/example/crusty/pull/43#issuecomment-101' \
      'https://github.com/example/other/pull/42#issuecomment-101' \
      $'https://github.com/example/crusty/pull/42#issuecomment-101\nextra'; do
    run_post unconfirmed-primary false "$head40" 'user read primary' primary_stdout="$receipt"
    RECIPE_VAR_crusty_verdict_posted="$(cat out)" RECIPE_VAR_autodrive_dry_run=false bash -c "$record_command" >/dev/null
    [ ! -e crusty-verdict-posted.txt ]
  done
  for receipt in '' '{}' 'invalid JSON' \
      '{"html_url":"https://github.com/example/crusty/pull/43#issuecomment-102"}' \
      '{"html_url":"https://github.com/example/crusty/pull/42#issuecomment-102\n"}'; do
    run_post unconfirmed-rest false "$head40" 'user read primary rest' primary_status=1 \
      'diagnostic=GraphQL: API rate limit exceeded' rest_stdout="$receipt"
    RECIPE_VAR_crusty_verdict_posted="$(cat out)" RECIPE_VAR_autodrive_dry_run=false bash -c "$record_command" >/dev/null
    [ ! -e crusty-verdict-posted.txt ]
  done
  run_post rest-issue-url true "$head40" 'user read primary rest' primary_status=1 \
    'diagnostic=GraphQL: API rate limit exceeded' \
    'rest_stdout={"id":102,"html_url":"https://github.com/Example/Crusty/issues/42#issuecomment-102"}'
  RECIPE_VAR_crusty_verdict_posted="$(cat out)" RECIPE_VAR_autodrive_dry_run=false bash -c "$record_command" >/dev/null
  grep -Fxq "CLEAN $head40" crusty-verdict-posted.txt

  sensitive="$(jq -c '.concerns = [
    {id:"/home/local-user/private",summary:"Local path in the concern ID."},
    {id:"mac-path",summary:"Wrote to /Users/local-user/private."},
    {id:"windows-path",summary:"Wrote to C:\\Users\\local-user\\private."},
    {id:"relative-home-path",summary:"Wrote to ~/.config/private."},
    {id:"github-token",summary:"Returned ghp_abcdefghijklmnopqrstuvwxyz0123456789."},
    {id:"env-assignment",summary:"APP_SETTING=violet"},
    {id:"credential-assignment",summary:"APP_SECRET=private-from-another-machine"},
    {id:"env-value",summary:"The value is a-private-setting."},
    {id:"public-value",summary:"The value is a-public-setting."},
    {id:"short-credential",summary:"Returned qZ7."},
    {id:"auth-output",summary:"Logged in to github.com account synthetic-account."},
    {id:"short-value",summary:"The response body contains violet."},
    {id:"single-character-value",summary:"The response marker is Q."},
    {id:"violet-mode",summary:"The setting needs validation."},
    {id:"status",summary:"ready"},
    {id:"wrong-exit-code",summary:"The command succeeds with exit_code=1."},
    {id:"flag-handling",summary:"The command ignores OPTION_MODE=compact."},
    {id:"safe",summary:"Keep this concern."}
  ]' <<< "$RECIPE_VAR_crusty_review")"
  printf '%s\n\n' "$first" > expected-body
  printf '    %s\n' \
    '[Concern ID withheld]: Local path in the concern ID.' \
    'mac-path: [Concern details withheld]' \
    'windows-path: [Concern details withheld]' \
    'relative-home-path: [Concern details withheld]' \
    'github-token: [Concern details withheld]' \
    'env-assignment: APP_SETTING=violet' \
    'credential-assignment: [Concern details withheld]' \
    'env-value: [Concern details withheld]' \
    'public-value: The value is a-public-setting.' \
    'short-credential: Returned qZ7.' \
    'auth-output: [Concern details withheld]' \
    'short-value: The response body contains violet.' \
    'single-character-value: The response marker is Q.' \
    'violet-mode: The setting needs validation.' \
    'status: [Concern details withheld]' \
    'wrong-exit-code: The command succeeds with exit_code=1.' \
    'flag-handling: The command ignores OPTION_MODE=compact.' \
    'safe: Keep this concern.' >> expected-body
  # Only credential-named variables with values of eight or more characters
  # are screened; the other values here are ordinary settings and stay visible.
  post_env=(APP_SETTING=violet OTHER_SETTING=a-public-setting OTHER_TOKEN=a-private-setting
    SYNTHETIC_PASSWORD=qZ7 APP_MARKER=Q 'APP_SESSION_SECRET=status: ready' RECIPE_VAR_crusty_review="$sensitive")
  run_post sensitive-text-primary true "$head40" 'user read primary' "${post_env[@]}"
  diff -u expected-body primary
  printf '%s\n' "$warning" > expected-err
  cmp expected-err err
  # Give the mock rejection its own value so it does not match exit_code=1.
  run_post sensitive-text-rest true "$head40" 'user read primary rest' "${post_env[@]}" primary_status=17 \
    'diagnostic=GraphQL: API rate limit exceeded'
  diff -u expected-body primary
  diff -u expected-body rest
  printf '%s\n' "$warning" 'WARNING: Crusty verdict post: GraphQL rejected the comment. Trying REST once.' > expected-err
  cmp expected-err err
  printf '%s\n' 'PASS: Crusty Bash verdict posting and round record contracts.'
)
